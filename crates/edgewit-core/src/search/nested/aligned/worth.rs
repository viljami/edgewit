//! What an object scores when each clause that matches it scores the same for every object.

use tantivy::Score;

use super::{Check, Known, check, least, texts};
use crate::{
    mapping::Mappings,
    search::{
        bm25::f32_of,
        compile::Context,
        dis_max::best,
        nested::{Nested, candidates},
        query::{Bool, Query},
    },
};

/// The score of the objects that a query matches.
pub enum Worth {
    Same(Score),
    /// Of a text query, by its place in [`Texts`](super::texts::Texts).
    Text(usize),
    /// A `bool`: the scores of its `must` clauses, and of the `should` clauses that match, each with the place of its
    /// check.
    Sum(Vec<Self>, Vec<(usize, Self)>),
    /// A `dis_max`: the best of its queries, each with the place of its check, and so much of the others.
    Best(Vec<(usize, Self)>, Score),
}

impl Worth {
    /// Of an object for which `is_met` tells whether it meets a check, and `of_text` what it scores for a text query.
    pub fn score(
        &self,
        is_met: &impl Fn(usize) -> bool,
        of_text: &impl Fn(usize) -> Score,
    ) -> Score {
        match self {
            Self::Same(score) => *score,
            Self::Text(text) => of_text(*text),
            Self::Sum(must, should) => {
                let should = should.iter().filter(|(check, _)| is_met(*check));
                let sum = |clauses: &mut dyn Iterator<Item = &Self>| {
                    let scores = clauses.map(|clause| f64::from(clause.score(is_met, of_text)));
                    f32_of(scores.fold(0.0, |sum, score| sum + score))
                };
                // Two sums, rounded each, as `boolean` adds them.
                sum(&mut must.iter()) + sum(&mut should.map(|(_, clause)| clause))
            }
            Self::Best(queries, tie_breaker) => {
                let met = queries.iter().filter(|(check, _)| is_met(*check));
                let scores = met.map(|(_, query)| query.score(is_met, of_text));
                best(scores, f64::from(*tie_breaker))
            }
        }
    }
}

/// Reads what the inner query of a `nested` query scores.
pub struct Reading<'a> {
    pub ctx: &'a Context<'a>,
    pub nested: &'a Nested,
    pub known: &'a mut Known,
    /// The checks so far, to which those of `should` clauses come.
    pub checks: &'a mut Vec<Check>,
}

impl Reading<'_> {
    /// What the objects that `query` matches score with `boost`, or `None` when that takes more than the clauses that
    /// match, such as the words of a text.
    pub fn worth(&mut self, query: &Query, boost: Score) -> Option<Worth> {
        if let Query::Bool(bool) = query {
            return self.sum(bool, boost * bool.boost);
        }
        if let Query::DisMax {
            queries,
            tie_breaker,
            boost: own,
        } = query
        {
            let mut parts = Vec::with_capacity(queries.len());
            for query in queries {
                let check = check(self.ctx, &self.nested.path, query, self.known)?;
                self.checks.push(check);
                parts.push((self.checks.len() - 1, self.worth(query, boost * own)?));
            }
            return Some(Worth::Best(parts, *tie_breaker));
        }
        if texts::field(self.ctx, query).is_some() {
            let text = self.known.texts.place(self.ctx, query)?;
            self.known.texts.boost(text, boost);
            return Some(Worth::Text(text));
        }
        same(self.ctx.mappings, query).map(|own| Worth::Same(own * boost))
    }

    fn sum(&mut self, bool: &Bool, boost: Score) -> Option<Worth> {
        let has = |clauses: &[Query]| !clauses.is_empty();
        if ![&bool.must, &bool.filter, &bool.must_not, &bool.should]
            .into_iter()
            .any(|clauses| has(clauses))
        {
            return Some(Worth::Same(boost));
        }
        let mut must = Vec::new();
        for query in &bool.must {
            if texts::field(self.ctx, query).is_some()
                && let Some(parts) = self.known.texts.all_parts(self.ctx, query)
            {
                must.extend(self.boosted(parts, boost).into_iter().map(Worth::Text));
                continue;
            }
            match self.worth(query, boost)? {
                Worth::Sum(inner, rest) if rest.is_empty() && is_plain(query) => must.extend(inner),
                worth => must.push(worth),
            }
        }
        let mut should = Vec::new();
        for query in &bool.should {
            if let Query::Match(words) = query
                && texts::field(self.ctx, query).is_some()
                && let Some(parts) = self.known.texts.parts(self.ctx, words, query)
            {
                for part in self.boosted(parts, boost) {
                    self.checks.push(Check::Text(part));
                    should.push((self.checks.len() - 1, Worth::Text(part)));
                }
                continue;
            }
            let check = check(self.ctx, &self.nested.path, query, self.known)?;
            self.checks.push(check);
            let at = self.checks.len() - 1;
            match self.worth(query, boost)? {
                Worth::Sum(all, inner) if all.is_empty() && is_any(query) => should.extend(inner),
                worth => should.push((at, worth)),
            }
        }
        Some(Worth::Sum(must, should))
    }

    /// The text queries at `parts`, whose scores count `boost` times.
    fn boosted(&mut self, parts: Vec<usize>, boost: Score) -> Vec<usize> {
        for part in &parts {
            self.known.texts.boost(*part, boost);
        }
        parts
    }
}

/// Whether Lucene takes the clauses of `query`, a `bool` in `must`, into the one around it.
fn is_plain(query: &Query) -> bool {
    matches!(query, Query::Bool(bool) if bool.boost.to_bits() == 1.0_f32.to_bits() && !bool.must.is_empty())
}

/// Whether Lucene takes the clauses of `query`, a `bool` in `should`, into the one around it.
fn is_any(query: &Query) -> bool {
    matches!(query, Query::Bool(bool)
        if least(bool) <= 1 && bool.boost.to_bits() == 1.0_f32.to_bits() && bool.filter.is_empty() && bool.must_not.is_empty())
}

/// The boost of `query` when that is all it scores.
fn same(mappings: &Mappings, query: &Query) -> Option<Score> {
    match query {
        Query::MatchAll { boost }
        | Query::ConstantScore { boost, .. }
        | Query::Exists { boost, .. } => Some(*boost),
        Query::Term { boost, .. } | Query::Terms { boost, .. } => {
            (!candidates::is_weighed(mappings, query)).then_some(*boost)
        }
        Query::Range(range) => Some(range.boost),
        Query::TermPattern(pattern) => Some(pattern.boost),
        Query::MatchNone | Query::Ids { .. } => Some(0.0),
        _ => None,
    }
}
