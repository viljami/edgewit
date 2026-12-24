//! What an `intervals` query looks for, built up as Lucene's `Intervals` does: alternatives inside a combination become
//! alternatives of combinations where the shortest place of each counts.

use std::{
    collections::{BTreeSet, HashMap},
    fmt,
    sync::Arc,
};

use super::{Mode, Together, is_over, too_many};
use crate::{
    error::IndexError,
    search::{fuzzy::Rule, limits::max_clauses, term_pattern::Kind},
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// A text without words, which is nowhere.
    Nothing,
    Word(String),
    /// The words that a pattern stands for in the index.
    Words {
        like: Alike,
        words: Arc<[String]>,
    },
    /// One right after the other.
    Block(Vec<Source>),
    Ordered(Vec<Source>),
    Unordered(Vec<Source>),
    /// Different ones, in their order.
    Any(Vec<Source>),
    /// The same thing `times` times, each at another place.
    Repeat {
        source: Box<Source>,
        times: usize,
        name: Option<&'static str>,
    },
    MaxGaps(i32, Box<Source>),
    /// With so many places before and after it.
    Extended(Box<Source>, i32, i32),
    /// The place before it, or the one after it.
    Beside(Box<Source>, Side),
    /// Those of the first that lie so to the second.
    Related(Relation, Box<Source>, Box<Source>),
    /// In another field.
    Fixed(String, Box<Source>),
}

/// What a word is like.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Alike {
    Pattern {
        kind: Kind,
        value: String,
        case_insensitive: bool,
    },
    /// `given` as the field's analyzer writes it, and how many edits away.
    Near {
        given: String,
        word: String,
        rule: Rule,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Relation {
    Containing,
    ContainedBy,
    NotContaining,
    NotContainedBy,
    Overlapping,
    NotOverlapping,
}

type Built = Result<Source, IndexError>;
type Split = Result<Vec<Source>, IndexError>;

impl Source {
    /// Does `with` for each word or pattern whose places can be part of its places, and the field that it is in.
    pub fn each_word<'a>(&'a self, field: &'a str, with: &mut impl FnMut(&'a str, &'a Self)) {
        match self {
            Self::Nothing => {}
            Self::Word(_) | Self::Words { .. } => with(field, self),
            Self::Block(all) | Self::Ordered(all) | Self::Unordered(all) | Self::Any(all) => {
                for source in all {
                    source.each_word(field, with);
                }
            }
            Self::Repeat { source, .. }
            | Self::MaxGaps(_, source)
            | Self::Extended(source, ..)
            | Self::Beside(source, _) => source.each_word(field, with),
            Self::Fixed(field, source) => source.each_word(field, with),
            Self::Related(relation, of, to) => {
                of.each_word(field, with);
                if !relation.is_negative() {
                    to.each_word(field, with);
                }
            }
        }
    }

    /// How many clauses Lucene counts in it.
    pub fn leaves(&self) -> usize {
        match self {
            Self::Nothing => 0,
            Self::Word(_) | Self::Words { .. } => 1,
            Self::Block(all) | Self::Ordered(all) | Self::Unordered(all) | Self::Any(all) => {
                all.iter().map(Self::leaves).sum()
            }
            Self::Repeat { source, .. }
            | Self::MaxGaps(_, source)
            | Self::Extended(source, ..)
            | Self::Beside(source, _)
            | Self::Fixed(_, source) => source.leaves(),
            Self::Related(_, of, to) => of.leaves() + to.leaves(),
        }
    }

    /// The width of its shortest place. Wraps around, as Java does.
    pub fn min_extent(&self) -> i32 {
        match self {
            Self::Nothing => 0,
            Self::Word(_) | Self::Words { .. } | Self::Beside(..) => 1,
            Self::Block(all) | Self::Ordered(all) | Self::Unordered(all) => {
                all.iter().map(Self::min_extent).fold(0, i32::wrapping_add)
            }
            Self::Any(all) => all.iter().map(Self::min_extent).min().unwrap_or(i32::MAX),
            Self::Repeat { source, .. } | Self::MaxGaps(_, source) | Self::Fixed(_, source) => {
                source.min_extent()
            }
            Self::Extended(source, before, after) => {
                let extent = before
                    .wrapping_add(source.min_extent())
                    .wrapping_add(*after);
                if extent < 0 { i32::MAX } else { extent }
            }
            Self::Related(_, of, _) => of.min_extent(),
        }
    }

    /// The alternatives that it is one of.
    pub fn alternatives(&self) -> Split {
        Ok(match self {
            Self::Nothing => Vec::new(),
            Self::Any(all) => all.clone(),
            Self::Ordered(all) => pull_up(all, Self::Ordered)?,
            Self::Unordered(all) => pull_up(all, Self::Unordered)?,
            Self::Extended(source, before, after) => {
                let all = source.alternatives()?;
                if all.is_empty() {
                    return Ok(vec![self.clone()]);
                }
                let all = all.into_iter();
                distinct(all.map(|one| Self::Extended(Box::new(one), *before, *after)))
            }
            Self::Fixed(field, source) => {
                let all = source.alternatives()?;
                if all.len() == 1 {
                    return Ok(vec![self.clone()]);
                }
                let all = all.into_iter();
                distinct(all.map(|one| Self::Fixed(field.clone(), Box::new(one))))
            }
            Self::Related(Relation::ContainedBy, of, to) => {
                each(to, |to| related(Relation::ContainedBy, of, &to))?
            }
            Self::Related(Relation::Containing, of, to) => {
                each(of, |of| related(Relation::Containing, &of, to))?
            }
            Self::Related(Relation::Overlapping, of, to) => {
                let both = [of.as_ref().clone(), to.as_ref().clone()];
                pull_up(&both, |both| {
                    related(Relation::Overlapping, &both[0], &both[1])
                })?
            }
            _ => vec![self.clone()],
        })
    }
}

fn related(relation: Relation, of: &Source, to: &Source) -> Source {
    Source::Related(relation, Box::new(of.clone()), Box::new(to.clone()))
}

/// One of each group of equal sources, in an order that tells equal alternatives.
fn distinct(all: impl Iterator<Item = Source>) -> Vec<Source> {
    all.collect::<BTreeSet<_>>().into_iter().collect()
}

/// The alternatives of `source` that differ in how short they can be: those of one word are one.
fn split(source: &Source) -> Split {
    let all = source.alternatives()?;
    let (short, long): (Vec<_>, Vec<_>) = all.into_iter().partition(|one| one.min_extent() == 1);
    let mut split = Vec::with_capacity(long.len() + 1);
    if !short.is_empty() {
        split.push(any(short));
    }
    split.extend(long);
    Ok(split)
}

/// `of` each combination of the alternatives of `parts`.
fn pull_up(parts: &[Source], of: impl Fn(Vec<Source>) -> Source) -> Split {
    let splits: Vec<_> = parts.iter().map(split).collect::<Result<_, _>>()?;
    let mut count = 1_usize;
    for split in &splits {
        count = count.saturating_mul(split.len());
        if split.len() > 1 && count > max_clauses() {
            return Err(too_many());
        }
    }
    // Lucene builds them all, then counts too many clauses in them.
    if count > 1 && is_over(count.saturating_mul(parts.len())) {
        return Err(IndexError::too_many_nested_clauses(max_clauses()));
    }
    let mut combined: Vec<Vec<Source>> = vec![Vec::with_capacity(parts.len())];
    for split in splits {
        let mut next = Vec::with_capacity(count);
        for one in split {
            next.extend(combined.iter().map(|before| {
                let mut before = before.clone();
                before.push(one.clone());
                before
            }));
        }
        combined = next;
    }
    Ok(combined.into_iter().map(of).collect())
}

/// `of` each of the alternatives of `source`.
fn each(source: &Source, of: impl Fn(Source) -> Source) -> Split {
    Ok(split(source)?.into_iter().map(of).collect())
}

/// One of `all`.
pub fn any(all: Vec<Source>) -> Source {
    let mut flat = Vec::with_capacity(all.len());
    for source in all {
        match source {
            Source::Any(inner) => flat.extend(inner),
            source => flat.push(source),
        }
    }
    let mut flat = distinct(flat.into_iter());
    if flat.len() == 1 {
        return flat.remove(0);
    }
    Source::Any(flat)
}

/// `sources`, one right after the other.
fn block(sources: &[Source]) -> Built {
    let blocks = pull_up(sources, |parts| {
        let mut flat = Vec::with_capacity(parts.len());
        for part in parts {
            match part {
                Source::Block(inner) => flat.extend(inner),
                part => flat.push(part),
            }
        }
        Source::Block(flat)
    })?;
    Ok(any(blocks))
}

fn repeat(source: Source, times: usize) -> Source {
    if times == 1 {
        return source;
    }
    Source::Repeat {
        source: Box::new(source),
        times,
        name: None,
    }
}

/// `of` the parts, or the only one that there is, which bears the `name` when it is a repeated one.
fn joined(
    mut parts: Vec<Source>,
    name: &'static str,
    of: impl Fn(Vec<Source>) -> Source,
) -> Source {
    if parts.len() > 1 {
        return of(parts);
    }
    match parts.remove(0) {
        Source::Repeat { source, times, .. } => Source::Repeat {
            source,
            times,
            name: Some(name),
        },
        one => one,
    }
}

fn ordered(sources: Vec<Source>) -> Source {
    let mut runs: Vec<(Source, usize)> = Vec::new();
    for source in sources {
        match runs.last_mut() {
            Some((last, times)) if *last == source => *times += 1,
            _ => runs.push((source, 1)),
        }
    }
    let parts = runs
        .into_iter()
        .map(|(source, times)| repeat(source, times));
    joined(parts.collect(), "ORDERED", Source::Ordered)
}

fn unordered(sources: Vec<Source>) -> Source {
    let mut places = HashMap::new();
    let mut counts: Vec<(Source, usize)> = Vec::new();
    for source in sources {
        let next = counts.len();
        let place = *places.entry(source.clone()).or_insert(next);
        if place == next {
            counts.push((source, 1));
        } else {
            counts[place].1 += 1;
        }
    }
    let parts = counts
        .into_iter()
        .map(|(source, times)| repeat(source, times));
    joined(parts.collect(), "UNORDERED", Source::Unordered)
}

fn max_gaps(most: i32, source: &Source) -> Built {
    let all = source.alternatives()?.into_iter();
    let limited = all.map(|one| Source::MaxGaps(most, Box::new(one)));
    Ok(any(limited.collect()))
}

/// `sources` as they lie `together`.
///
/// # Errors
///
/// Lucene's `illegal_argument_exception` for too many combinations of alternatives, or `too_many_nested_clauses` for
/// too many words in them.
pub fn combine(mut sources: Vec<Source>, together: Together) -> Built {
    if sources.len() < 2 {
        return Ok(sources.pop().unwrap_or(Source::Nothing));
    }
    let Together {
        max_gaps: most,
        mode,
    } = together;
    let inner = match mode {
        Mode::Ordered if most == 0 => return block(&sources),
        Mode::Ordered => ordered(sources),
        Mode::Unordered => unordered(sources),
        Mode::UnorderedNoOverlap => {
            let mut rest = sources.into_iter();
            let mut inner = rest.next().unwrap_or(Source::Nothing);
            for (at, next) in rest.enumerate() {
                if at > 0 && most != -1 {
                    inner = max_gaps(most, &inner)?;
                }
                // Each step doubles what is there.
                if is_over(2 * (inner.leaves() + next.leaves())) {
                    return Err(IndexError::too_many_nested_clauses(max_clauses()));
                }
                let there = ordered(vec![inner.clone(), next.clone()]);
                let back = ordered(vec![next, inner]);
                inner = any(vec![there, back]);
            }
            inner
        }
    };
    if most == -1 {
        return Ok(inner);
    }
    max_gaps(most, &inner)
}

/// The places of `of` that lie to those of `to` as `relation` says.
///
/// # Errors
///
/// Those of [`combine`].
pub fn relate(relation: Relation, of: &Source, to: &Source) -> Built {
    Ok(any(match relation {
        Relation::ContainedBy | Relation::NotContainedBy => {
            each(to, |to| related(relation, of, &to))?
        }
        Relation::Containing | Relation::NotContaining => {
            each(of, |of| related(relation, &of, to))?
        }
        Relation::Overlapping | Relation::NotOverlapping => {
            return Ok(related(relation, of, to));
        }
    }))
}

/// The places of `of` on the `side` of those of `to`.
///
/// # Errors
///
/// Those of [`combine`].
pub fn beside(side: Side, of: &Source, to: Source) -> Built {
    let (before, after) = match side {
        Side::Before => (i32::MAX, 0),
        Side::After => (0, i32::MAX),
    };
    let next = Box::new(Source::Beside(Box::new(to), side));
    relate(
        Relation::ContainedBy,
        of,
        &Source::Extended(next, before, after),
    )
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |all: &[Self]| -> Vec<String> { all.iter().map(Self::to_string).collect() };
        match self {
            Self::Nothing => f.write_str("no_match"),
            Self::Word(word) => f.write_str(word),
            Self::Words { like, .. } => write!(f, "MultiTerm({like})"),
            Self::Block(all) => write!(f, "BLOCK({})", list(all).join(",")),
            Self::Ordered(all) => write!(f, "ORDERED({})", list(all).join(",")),
            Self::Unordered(all) => write!(f, "UNORDERED({})", list(all).join(",")),
            Self::Any(all) => {
                let mut all = list(all);
                all.sort_unstable();
                write!(f, "or({})", all.join(","))
            }
            Self::Repeat {
                source,
                times,
                name,
            } => {
                let all = vec![source.to_string(); *times].join(",");
                match name {
                    Some(name) => write!(f, "{name}({all})"),
                    None => f.write_str(&all),
                }
            }
            Self::MaxGaps(most, source) => write!(f, "MAXGAPS/{most}({source})"),
            Self::Extended(source, before, after) => write!(f, "EXTEND({source},{before},{after})"),
            Self::Beside(source, Side::Before) => write!(f, "PRECEDING({source})"),
            Self::Beside(source, Side::After) => write!(f, "FOLLOWING({source})"),
            Self::Related(relation, of, to) => write!(f, "{}({of},{to})", relation.shown()),
            Self::Fixed(field, source) => write!(f, "FIELD({field},{source})"),
        }
    }
}

impl fmt::Display for Alike {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pattern {
                kind: Kind::Prefix,
                value,
                ..
            } => write!(f, "{value}*"),
            Self::Pattern { value, .. } => f.write_str(value),
            Self::Near { given, .. } => f.write_str(given),
        }
    }
}

impl Relation {
    /// Whether the places are those that do not lie so.
    pub fn is_negative(self) -> bool {
        matches!(
            self,
            Self::NotContaining | Self::NotContainedBy | Self::NotOverlapping
        )
    }

    fn shown(self) -> &'static str {
        match self {
            Self::Containing => "CONTAINING",
            Self::ContainedBy => "CONTAINED_BY",
            Self::NotContaining => "NOT_CONTAINING",
            Self::NotContainedBy => "NOT_CONTAINED_BY",
            Self::Overlapping => "OVERLAPPING",
            Self::NotOverlapping => "NON_OVERLAPPING",
        }
    }
}
