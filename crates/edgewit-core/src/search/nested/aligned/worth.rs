//! What an object scores when each clause that matches it scores the same for every object.

use tantivy::Score;

use super::{Check, check};
use crate::{
    mapping::Mappings,
    search::{
        bm25::f32_of,
        compile::Context,
        nested::{Nested, candidates},
        query::{Bool, Query},
    },
};

/// The score of the objects that a query matches.
pub enum Worth {
    Same(Score),
    /// A `bool`: the scores of its `must` clauses, and of the `should` clauses that match, each with the place of its
    /// check.
    Sum(Vec<Self>, Vec<(usize, Self)>),
}

impl Worth {
    /// Of an object for which `is_met` tells whether it meets a check.
    pub fn score(&self, is_met: &impl Fn(usize) -> bool) -> Score {
        match self {
            Self::Same(score) => *score,
            Self::Sum(must, should) => {
                let should = should.iter().filter(|(check, _)| is_met(*check));
                let clauses = must.iter().chain(should.map(|(_, clause)| clause));
                let scores = clauses.map(|clause| f64::from(clause.score(is_met)));
                f32_of(scores.fold(0.0, |sum, score| sum + score))
            }
        }
    }
}

/// Reads what the inner query of a `nested` query scores.
pub struct Reading<'a> {
    pub ctx: &'a Context<'a>,
    pub nested: &'a Nested,
    pub fields: &'a mut Vec<String>,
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
        let must = bool
            .must
            .iter()
            .map(|query| self.worth(query, boost))
            .collect::<Option<_>>()?;
        let mut should = Vec::new();
        for query in &bool.should {
            let check = check(self.ctx, self.nested, query, self.fields)?;
            self.checks.push(check);
            should.push((self.checks.len() - 1, self.worth(query, boost)?));
        }
        Some(Worth::Sum(must, should))
    }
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
        _ => None,
    }
}
