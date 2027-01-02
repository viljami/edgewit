//! The steps of Lucene 10's `BooleanQuery.rewrite` that change how a `bool` adds its scores, in Lucene's order, each
//! applied and then the whole list again from the top, until none applies:
//!
//! 1. a `should` clause that no document can match is dropped;
//! 2. a `filter` clause that equals a `must` clause is dropped;
//! 3. a `should` clause that equals a `filter` clause becomes a `must` clause, one fewer needing to match;
//! 4. repeated `should` clauses (at most one `should` needing to match) become one, their boosts summed;
//! 5. so do repeated `must` clauses;
//! 6. nested pure disjunctions in `should` are inlined (at most one needing to match);
//! 7. nested conjunctions in `must` and `filter` are inlined: a `match` whose terms all must match, or a `bool` of
//!    only `must`, `filter` and `must_not` clauses;
//! 8. `should` clauses that all must match become `must` clauses;
//! 9. a lone `must` clause that is a pure disjunction becomes the `should` clauses, unless there are some or some must
//!    match.
//!
//! Each changes the sums that are rounded to `f32` (see the parent module), so leaving one out moves scores by an ulp
//! or two. Clauses are compared as Lucene compares them only where Edgewit can tell: words, synonyms and phrases on a
//! text field, alone or as a disjunction.

use std::collections::{HashMap, HashSet};

use tantivy::{Term, query::EmptyQuery};

use super::{
    super::{
        bm25::{Clause, TextQuery, f32_of},
        compile::Compiled,
    },
    SumBool,
};

/// The documents of `must`, with its scores, that `filter` has too.
pub fn both(must: Compiled, filter: Compiled) -> Compiled {
    Box::new(SumBool {
        must: vec![must],
        filter: vec![filter],
        must_not: Vec::new(),
        should: Vec::new(),
        minimum: 0,
        boost: 1.0,
        is_lone_filter: false,
        is_explained: false,
    })
}

/// A `must` or `should` clause, with the clauses Lucene would inline when it is a pure disjunction.
pub(super) struct Item {
    /// `None` for a `bool`, which is built from its parts where it is not inlined: to compile both would double the
    /// work at each level of nesting.
    pub whole: Option<Compiled>,
    pub parts: Option<Vec<Compiled>>,
}

impl Item {
    /// A clause that is `parts`, any of which may match, or `whole`: Lucene has rewritten it before it looks at the
    /// clauses around it.
    pub fn new(whole: Option<Compiled>, parts: Option<Vec<Compiled>>) -> Self {
        let Some(parts) = parts else {
            let bool = whole
                .as_ref()
                .and_then(|whole| whole.downcast_ref::<SumBool>());
            return match bool.filter(|bool| bool.is_disjunction()) {
                Some(bool) => Self {
                    parts: Some(bool.should.iter().map(|part| part.box_clone()).collect()),
                    whole: None,
                },
                None => Self { whole, parts },
            };
        };
        let mut clauses = one_of(parts);
        clauses.rewrite();
        if clauses.should.len() == 1 {
            return clauses.should.remove(0);
        }
        let parts = clauses.should.into_iter().map(Self::into_whole).collect();
        Self {
            whole,
            parts: Some(parts),
        }
    }

    pub fn single(whole: Compiled) -> Self {
        Self {
            whole: Some(whole),
            parts: None,
        }
    }

    fn is_impossible(&self) -> bool {
        match (&self.whole, &self.parts) {
            (_, Some(parts)) => parts.iter().all(is_nothing),
            (whole, None) => whole.as_ref().is_some_and(is_nothing),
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

/// Whether `query` is known to match no document.
fn is_nothing(query: &Compiled) -> bool {
    query.downcast_ref::<EmptyQuery>().is_some()
}

/// `query` as a clause whose score nobody reads: Lucene drops its boosts.
pub(super) fn without_boosts(mut query: Compiled) -> Compiled {
    if let Some(text) = query.downcast_mut::<TextQuery>() {
        text.boost = 1.0;
        for clause in &mut text.clauses {
            clause.boost = 1.0;
        }
    }
    query
}

/// `query` with `boost` around it, where its own can hold that.
pub(super) fn boosted(mut query: Compiled, boost: f32) -> Result<Compiled, Compiled> {
    let Some(text) = query.downcast_mut::<TextQuery>() else {
        return Err(query);
    };
    *own_boost(text) *= boost;
    Ok(query)
}

/// The boost around all of `text`: that of one clause is its own.
fn own_boost(text: &mut TextQuery) -> &mut f32 {
    match text.clauses.as_mut_slice() {
        [clause] => &mut clause.boost,
        _ => &mut text.boost,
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

/// A clause as Lucene's `equals` sees it: the field, how many must match, and what it looks for there with the boosts,
/// sorted (a disjunction's order does not matter).
type Unboosted = (String, usize, Vec<(Wanted, u32)>);

/// The same with the boost around it.
type Key = (Unboosted, u32);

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
        while self.drop_impossible()
            || self.filter_also_must()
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

    /// Makes them those of a query whose score nobody reads: Lucene then only filters by its `must` clauses, and drops
    /// `should` clauses that need not match.
    pub fn unscored(&mut self) {
        let must = std::mem::take(&mut self.must).into_iter();
        self.filter
            .extend(must.map(|item| without_boosts(item.into_whole())));
        if self.minimum == 0 && !self.filter.is_empty() {
            self.should.clear();
        }
        for item in &mut self.should {
            item.whole = item.whole.take().map(without_boosts);
            let parts = item.parts.take();
            item.parts = parts.map(|parts| parts.into_iter().map(without_boosts).collect());
        }
    }

    fn drop_impossible(&mut self) -> bool {
        let before = self.should.len();
        self.should.retain(|item| !item.is_impossible());
        self.should.len() != before
    }

    /// Whether no document can match, once rewritten.
    pub fn is_impossible(&self) -> bool {
        (self.must.is_empty() && self.filter.is_empty() && self.should.is_empty())
            || self.must.iter().any(Item::is_impossible)
            || self.filter.iter().any(is_nothing)
            || self.should.len() < self.minimum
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
            if let Some(terms) = item.alone().and_then(conjunction_terms) {
                must.extend(terms.into_iter().map(Item::single));
                any = true;
            } else if let Some(inner) = item
                .alone()
                .and_then(|whole| whole.downcast_ref::<SumBool>())
                && inner.should.is_empty()
                && inner.minimum == 0
                && inner.boost.to_bits() == 1.0_f32.to_bits()
                && !inner.is_lone_filter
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
            if let Some(terms) = conjunction_terms(&query) {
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

/// The clauses `parts`, any of which may match.
fn one_of(parts: Vec<Compiled>) -> Clauses {
    Clauses {
        must: Vec::new(),
        filter: Vec::new(),
        must_not: Vec::new(),
        should: parts.into_iter().map(Item::single).collect(),
        minimum: 0,
    }
}

/// A `bool` of the `should` clauses `parts`, one of which must match.
fn any_of(parts: Vec<Compiled>) -> Compiled {
    let mut clauses = one_of(parts);
    clauses.rewrite();
    Box::new(SumBool {
        must: Vec::new(),
        filter: Vec::new(),
        must_not: Vec::new(),
        should: clauses.should.into_iter().map(Item::into_whole).collect(),
        minimum: 1,
        boost: 1.0,
        is_lone_filter: false,
        is_explained: false,
    })
}

/// Merges the items of `items` that are the same text query into the first of them, its boost the sum of theirs
/// (summed in `f64`, as Lucene does). True when any merged.
fn merge_repeats(items: &mut Vec<Item>) -> bool {
    // The first item of each, and its boost so far.
    let mut firsts: HashMap<Unboosted, (usize, f64)> = HashMap::new();
    let mut repeats = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some((of, boost)) = item.whole.as_ref().and_then(query_key) else {
            continue;
        };
        let boost = f64::from(f32::from_bits(boost));
        match firsts.entry(of) {
            std::collections::hash_map::Entry::Occupied(mut first) => {
                first.get_mut().1 += boost;
                repeats.push(index);
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert((index, boost));
            }
        }
    }
    if repeats.is_empty() {
        return false;
    }
    let mut index = 0;
    for (first, sum) in firsts.into_values() {
        let item = &mut items[first];
        let whole = item.whole.as_mut();
        if let Some(text) = whole.and_then(|whole| whole.downcast_mut::<TextQuery>()) {
            let boost = own_boost(text);
            if boost.to_bits() != f32_of(sum).to_bits() {
                *boost = f32_of(sum);
                // Lucene inlines no disjunction with a boost around it.
                item.parts = None;
            }
        }
    }
    items.retain(|_| {
        let keep = repeats.binary_search(&index).is_err();
        index += 1;
        keep
    });
    true
}

/// An item's [`Key`]: its parts' terms when it is a disjunction, else its own.
fn key(item: &Item) -> Option<Key> {
    let Some(parts) = &item.parts else {
        return query_key(item.whole.as_ref()?);
    };
    let mut path = None;
    let mut terms = Vec::new();
    for part in parts {
        let ((part_path, _, mut part_terms), boost) = query_key(part)?;
        let [(_, own)] = part_terms.as_mut_slice() else {
            return None;
        };
        if path.as_ref().is_some_and(|path| *path != part_path) {
            return None;
        }
        *own = boost;
        path = Some(part_path);
        terms.append(&mut part_terms);
    }
    terms.sort();
    Some(((path?, 1, terms), 1.0_f32.to_bits()))
}

/// The [`Key`] of a `filter` clause. One whose words all must match equals no clause that scores: to Lucene, its words
/// are `filter` clauses, not `must` clauses.
fn filter_key(query: &Compiled) -> Option<Key> {
    query_key(query).filter(|((_, minimum, terms), _)| *minimum == 1 || *minimum < terms.len())
}

/// The [`Key`] of a text query.
fn query_key(query: &Compiled) -> Option<Key> {
    let text = query.downcast_ref::<TextQuery>()?;
    let one = 1.0_f32.to_bits();
    let (terms, boost) = match text.clauses.as_slice() {
        [clause] => (vec![(Wanted::of(clause), one)], clause.boost.to_bits()),
        clauses => {
            let clauses = clauses.iter();
            let mut terms: Vec<(Wanted, u32)> = clauses
                .map(|clause| (Wanted::of(clause), clause.boost.to_bits()))
                .collect();
            terms.sort();
            (terms, text.boost.to_bits())
        }
    };
    Some(((text.path.clone(), text.minimum, terms), boost))
}

/// The terms of a text query that matches only where all of its two or more terms do (`match` with `operator: and`,
/// or a `minimum_should_match` of all of them), each as a query of its own. A boosted `match` is not one where it
/// scores: Lucene wraps it in a `BoostQuery`, which it does not inline.
#[must_use]
pub fn conjunction_terms(query: &Compiled) -> Option<Vec<Compiled>> {
    let text = query.downcast_ref::<TextQuery>()?;
    if text.clauses.len() < 2
        || text.minimum != text.clauses.len()
        || text.clauses.iter().any(|clause| clause.term().is_none())
        || text.boost.to_bits() != 1.0_f32.to_bits()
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
                    boost: 1.0,
                    ..text.clone()
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
