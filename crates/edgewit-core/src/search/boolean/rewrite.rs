//! The steps of Lucene 10's `BooleanQuery.rewrite` that change how a `bool` adds its scores, in Lucene's order, each
//! applied and then the whole list again from the top, until none applies:
//!
//! 1. a `filter` clause that equals a `must` clause is dropped;
//! 2. a `should` clause that equals a `filter` clause becomes a `must` clause, one fewer needing to match;
//! 3. repeated `should` terms (at most one `should` needing to match) become one term, their boosts summed;
//! 4. so do repeated `must` terms;
//! 5. nested pure disjunctions in `should` are inlined (at most one needing to match);
//! 6. nested conjunctions in `must` and `filter` are inlined: a `match` whose terms all must match, or a `bool` of
//!    only `must`, `filter` and `must_not` clauses;
//! 7. `should` clauses that all must match become `must` clauses;
//! 8. a lone `must` clause that is a pure disjunction becomes the `should` clauses, unless there are some or some must
//!    match.
//!
//! Each changes the sums that are rounded to `f32` (see the parent module), so leaving one out moves scores by an ulp
//! or two. Clauses are compared as Lucene compares them only where Edgewit can tell: words, synonyms and phrases on a
//! text field, alone or as a disjunction.

use std::collections::{HashMap, HashSet};

use tantivy::Term;

use super::{
    super::{
        bm25::{Clause, TextQuery, f32_of},
        compile::Compiled,
    },
    SumBool,
};

/// A `must` or `should` clause, with the clauses Lucene would inline when it is a pure disjunction.
pub(super) struct Item {
    /// `None` for a `bool`, which is built from its parts where it is not inlined: to compile both would double the
    /// work at each level of nesting.
    pub whole: Option<Compiled>,
    pub parts: Option<Vec<Compiled>>,
}

impl Item {
    pub fn single(whole: Compiled) -> Self {
        Self {
            whole: Some(whole),
            parts: None,
        }
    }

    /// The clause, when it is not a disjunction to inline.
    fn alone(&self) -> Option<&Compiled> {
        self.whole.as_ref().filter(|_| self.parts.is_none())
    }

    pub fn into_whole(self) -> Compiled {
        self.whole
            .unwrap_or_else(|| any_of(self.parts.unwrap_or_default()))
    }
}

/// What a word, its synonyms or a phrase look for: equal ones are one query to Lucene, whatever their boosts.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Wanted {
    terms: Vec<(Term, u32)>,
    others: Vec<(usize, Term)>,
    slop: u32,
}

impl Wanted {
    fn of(clause: &Clause) -> Self {
        Self {
            terms: clause.terms.clone(),
            others: clause.others.clone(),
            slop: clause.slop,
        }
    }
}

/// A clause as Lucene's `equals` sees it: the field and what it looks for there with the boosts, sorted (a disjunction's
/// order does not matter).
type Key = (String, Vec<(Wanted, u32)>);

/// The clauses of a `bool` as Lucene's rewrite sees them. `minimum` is Lucene's `minimumNumberShouldMatch`: the
/// request's `minimum_should_match`, or 0 without one.
pub(super) struct Clauses {
    pub must: Vec<Item>,
    pub filter: Vec<Compiled>,
    pub must_not: Vec<Compiled>,
    pub should: Vec<Item>,
    pub minimum: usize,
}

impl Clauses {
    /// Applies the rewrites until none changes the clauses.
    pub fn rewrite(&mut self) {
        while self.filter_also_must()
            || self.filter_also_should()
            || (self.minimum <= 1 && merge_repeats(&mut self.should))
            || merge_repeats(&mut self.must)
            || (self.minimum <= 1 && self.inline_disjunctions())
            || self.inline_conjunctions()
            || self.inline_filter_conjunctions()
            || self.all_should()
            || self.lone_must_disjunction()
        {}
    }

    fn filter_also_must(&mut self) -> bool {
        let musts: HashSet<Key> = self.must.iter().filter_map(key).collect();
        let before = self.filter.len();
        self.filter
            .retain(|query| filter_key(query).is_none_or(|filter| !musts.contains(&filter)));
        self.filter.len() != before
    }

    fn filter_also_should(&mut self) -> bool {
        let filters: HashSet<Key> = self.filter.iter().filter_map(filter_key).collect();
        let (moved, kept): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.should)
            .into_iter()
            .partition(|item| key(item).is_some_and(|key| filters.contains(&key)));
        self.should = kept;
        self.minimum = self.minimum.saturating_sub(moved.len());
        let any = !moved.is_empty();
        self.must.extend(moved);
        any
    }

    fn inline_disjunctions(&mut self) -> bool {
        if self.should.iter().all(|item| item.parts.is_none()) {
            return false;
        }
        self.should = std::mem::take(&mut self.should)
            .into_iter()
            .flat_map(|item| match item.parts {
                Some(parts) => parts.into_iter().map(Item::single).collect(),
                None => vec![item],
            })
            .collect();
        true
    }

    fn inline_conjunctions(&mut self) -> bool {
        let mut any = false;
        let mut must = Vec::new();
        for item in std::mem::take(&mut self.must) {
            if let Some(terms) = item
                .alone()
                .and_then(|whole| conjunction_terms(whole, false))
            {
                must.extend(terms.into_iter().map(Item::single));
                any = true;
            } else if let Some(inner) = item
                .alone()
                .and_then(|whole| whole.downcast_ref::<SumBool>())
                && inner.should.is_empty()
                && inner.minimum == 0
                && inner.boost.to_bits() == 1.0_f32.to_bits()
                && !inner.must.is_empty()
            {
                must.extend(
                    inner
                        .must
                        .iter()
                        .map(|query| Item::single(query.box_clone())),
                );
                self.filter
                    .extend(inner.filter.iter().map(|query| query.box_clone()));
                self.must_not
                    .extend(inner.must_not.iter().map(|query| query.box_clone()));
                any = true;
            } else {
                must.push(item);
            }
        }
        self.must = must;
        any
    }

    /// As [`Clauses::inline_conjunctions`] for `filter` clauses, whose boosts do not count, whose inner `must`
    /// clauses become `filter` clauses, and whose `should` clauses only score.
    fn inline_filter_conjunctions(&mut self) -> bool {
        let mut any = false;
        let mut filter = Vec::new();
        for query in std::mem::take(&mut self.filter) {
            if let Some(terms) = conjunction_terms(&query, true) {
                filter.extend(terms);
                any = true;
            } else if let Some(inner) = query.downcast_ref::<SumBool>()
                && inner.minimum == 0
                && !(inner.must.is_empty() && inner.filter.is_empty())
            {
                filter.extend(
                    inner
                        .must
                        .iter()
                        .chain(&inner.filter)
                        .map(|query| query.box_clone()),
                );
                self.must_not
                    .extend(inner.must_not.iter().map(|query| query.box_clone()));
                any = true;
            } else {
                filter.push(query);
            }
        }
        self.filter = filter;
        any
    }

    fn all_should(&mut self) -> bool {
        if self.should.is_empty() || self.should.len() != self.minimum {
            return false;
        }
        self.must.append(&mut self.should);
        self.minimum = 0;
        true
    }

    fn lone_must_disjunction(&mut self) -> bool {
        let asked = self.minimum > 0 || !self.should.is_empty();
        if asked || self.must.len() != 1 || self.must[0].parts.is_none() {
            return false;
        }
        let parts = self
            .must
            .pop()
            .and_then(|item| item.parts)
            .unwrap_or_default();
        self.should = parts.into_iter().map(Item::single).collect();
        self.minimum = self.minimum.max(1);
        true
    }
}

/// A `bool` of the `should` clauses `parts`, one of which must match.
fn any_of(parts: Vec<Compiled>) -> Compiled {
    let mut clauses = Clauses {
        must: Vec::new(),
        filter: Vec::new(),
        must_not: Vec::new(),
        should: parts.into_iter().map(Item::single).collect(),
        minimum: 0,
    };
    clauses.rewrite();
    Box::new(SumBool {
        must: Vec::new(),
        filter: Vec::new(),
        must_not: Vec::new(),
        should: clauses.should.into_iter().map(Item::into_whole).collect(),
        minimum: 1,
        boost: 1.0,
    })
}

/// Merges the items of `items` that are the same single term into the first of them, its boost the sum of theirs
/// (summed in `f64`, as Lucene does). True when any merged.
fn merge_repeats(items: &mut Vec<Item>) -> bool {
    // The first item of each term, and its boost so far.
    let mut firsts: HashMap<(String, Wanted), (usize, f64)> = HashMap::new();
    let mut repeats = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some((path, word, boost)) = single(item) else {
            continue;
        };
        match firsts.entry((path, word)) {
            std::collections::hash_map::Entry::Occupied(mut first) => {
                first.get_mut().1 += f64::from(boost);
                repeats.push(index);
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert((index, f64::from(boost)));
            }
        }
    }
    if repeats.is_empty() {
        return false;
    }
    for (index, sum) in firsts.into_values() {
        if let Some(text) = items[index]
            .whole
            .as_mut()
            .and_then(|whole| whole.downcast_mut::<TextQuery>())
            && let [clause] = text.clauses.as_mut_slice()
        {
            clause.boost = f32_of(sum);
        }
    }
    let mut index = 0;
    items.retain(|_| {
        let keep = repeats.binary_search(&index).is_err();
        index += 1;
        keep
    });
    true
}

/// The field, what is looked for there and the boost of an item that is a single clause on a text field.
fn single(item: &Item) -> Option<(String, Wanted, f32)> {
    let text = item.alone()?.downcast_ref::<TextQuery>()?;
    match text.clauses.as_slice() {
        [clause] => Some((text.path.clone(), Wanted::of(clause), clause.boost)),
        _ => None,
    }
}

/// An item's [`Key`]: its parts' terms when it is a disjunction, else its own.
fn key(item: &Item) -> Option<Key> {
    let Some(parts) = &item.parts else {
        return query_key(item.whole.as_ref()?);
    };
    let mut path = None;
    let mut terms = Vec::new();
    for part in parts {
        let (part_path, mut part_terms) = query_key(part)?;
        if part_terms.len() != 1 || path.as_ref().is_some_and(|path| *path != part_path) {
            return None;
        }
        path = Some(part_path);
        terms.append(&mut part_terms);
    }
    terms.sort();
    Some((path?, terms))
}

/// A filter's [`Key`]: a single term's boost does not count, as Lucene drops the boost of a clause that does not
/// score.
fn filter_key(query: &Compiled) -> Option<Key> {
    let (path, mut terms) = query_key(query)?;
    if let [(_, boost)] = terms.as_mut_slice() {
        *boost = 1.0_f32.to_bits();
    }
    Some((path, terms))
}

/// The [`Key`] of a text query, any one of whose clauses matches.
fn query_key(query: &Compiled) -> Option<Key> {
    let text = query.downcast_ref::<TextQuery>()?;
    if text.minimum > 1 {
        return None;
    }
    let clauses = text.clauses.iter();
    let mut terms: Vec<(Wanted, u32)> = clauses
        .map(|clause| (Wanted::of(clause), clause.boost.to_bits()))
        .collect();
    terms.sort();
    Some((text.path.clone(), terms))
}

/// The terms of a text query that matches only where all of its two or more terms do (`match` with `operator: and`,
/// or a `minimum_should_match` of all of them), each as a query of its own. A boosted `match` is not one where it
/// scores (`any_boost` false): Lucene wraps it in a `BoostQuery`, which it does not inline.
fn conjunction_terms(query: &Compiled, any_boost: bool) -> Option<Vec<Compiled>> {
    let text = query.downcast_ref::<TextQuery>()?;
    // A repeated word is one clause boosted by its count (see `text::match_query`); a `match`'s own boost multiplies
    // every clause, so without one the smallest boost is 1.
    let smallest = text
        .clauses
        .iter()
        .map(|clause| clause.boost)
        .fold(f32::INFINITY, f32::min);
    if text.clauses.len() < 2
        || text.minimum != text.clauses.len()
        || text.clauses.iter().any(|clause| clause.term().is_none())
        || !any_boost && smallest.to_bits() != 1.0_f32.to_bits()
    {
        return None;
    }
    Some(
        text.clauses
            .iter()
            .map(|clause| -> Compiled {
                Box::new(TextQuery {
                    clauses: vec![clause.clone()],
                    minimum: 1,
                    ..text.clone()
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
