//! `bool` as Lucene 10 scores it for OpenSearch 3 (ADR 0008, 0011): nested pure disjunctions are flattened into
//! their parent's `should` clauses (`BooleanQuery.rewrite`), the scores of `must` clauses and of matching `should`
//! clauses are each summed in `f64` and rounded to `f32` (conjunction and disjunction scorers), and the two sums
//! are added in `f32` (`ReqOptSumScorer`). `filter` and `must_not` add nothing.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{
        AllQuery, ConstScoreQuery, EmptyQuery, EnableScoring, Explanation, Query as TantivyQuery,
        Scorer, Weight,
    },
};

use super::{
    compile::{Compiled, Context, compile},
    explain::{
        boosted,
        told::{self, Told},
    },
    gathered::Gathered,
    minimum,
    nested::candidates,
    query::{Bool, Query},
};
use crate::error::IndexError;
use inline::{lone_clause, pure_disjunction};
use lazy::{Judge, Postponed, is_lazy};
pub use rewrite::conjunction_terms;
use scorer::SumBoolScorer;

/// Compiles a `bool` query.
///
/// # Errors
///
/// Those of its clauses.
pub fn boolean(ctx: &Context<'_>, query: &Bool) -> Result<Compiled, IndexError> {
    let clauses = [&query.must, &query.must_not, &query.should, &query.filter];
    let asked = clauses.map(Vec::len).iter().sum();
    super::limits::check_clauses(ctx, asked)?;
    if asked == 0 {
        // Every document, whatever `minimum_should_match` says.
        let all = Box::new(AllQuery);
        return Ok(Box::new(ConstScoreQuery::new(all, query.boost)));
    }
    let within = candidates::required(ctx, query)?;
    let ctx = &Context {
        nesting: ctx.nesting.within(&within),
        ..*ctx
    };
    let unscored = &ctx.unscored();
    let asked_required = !query.must.is_empty() || !query.filter.is_empty();
    let items = |clauses: &[Query]| -> Result<Vec<rewrite::Item>, IndexError> {
        clauses
            .iter()
            .map(|clause| {
                let clause = lone_clause(clause, true);
                // What takes the parts out of a clause leaves its clock behind.
                let parts = match ctx.profile {
                    None => pure_disjunction(clause, ctx)?,
                    Some(_) => None,
                };
                let whole = match (clause, &parts) {
                    (Query::Bool(_), Some(_)) => None,
                    _ => Some(compile(clause, ctx)?),
                };
                Ok(rewrite::Item::new(whole, parts))
            })
            .collect()
    };
    let filter = query
        .filter
        .iter()
        .map(|clause| compile(lone_clause(clause, false), unscored).map(rewrite::without_boosts))
        .collect::<Result<Vec<_>, _>>()?;
    let must_not = query
        .must_not
        .iter()
        .map(|clause| compile(lone_clause(clause, false), unscored))
        .collect::<Result<Vec<_>, _>>()?;
    let should_count = query.should.len();
    // Lucene's rewrite works with `minimumNumberShouldMatch`, which is 0 without `minimum_should_match`.
    let mut clauses = rewrite::Clauses {
        must: items(&query.must)?,
        filter,
        must_not,
        should: items(&query.should)?,
        minimum: query
            .minimum_should_match
            .as_deref()
            .map_or(Ok(0), |spec| minimum::required(ctx, spec, should_count))?,
    };
    if !asked_required && should_count == 0 {
        // Only `must_not`: every other document matches, scoring 0, whatever `minimum_should_match` says.
        if ctx.explained.is_some() {
            clauses.filter.push(told::every());
        } else {
            let all = Box::new(ConstScoreQuery::new(Box::new(AllQuery), 0.0));
            clauses.must.push(rewrite::Item::single(all));
        }
        clauses.minimum = 0;
    }
    if ctx.nesting.is_unscored() {
        clauses.unscored();
    }
    let is_lone_filter = is_lone_filter(query);
    Ok(built(
        clauses,
        query.boost,
        (is_lone_filter, ctx.explained.is_some()),
    ))
}

/// Whether `query` is one `filter` alone.
fn is_lone_filter(query: &Bool) -> bool {
    let others = [&query.must, &query.must_not, &query.should];
    query.filter.len() == 1 && others.iter().all(|clauses| clauses.is_empty())
}

/// The query of `clauses`, rewritten, with `boost` around them.
fn built(
    mut clauses: rewrite::Clauses,
    boost: f32,
    (is_lone_filter, is_explained): (bool, bool),
) -> Compiled {
    clauses.rewrite();
    if clauses.is_impossible() {
        return Box::new(EmptyQuery);
    }
    let rewrite::Clauses {
        must,
        filter,
        must_not,
        should,
        minimum,
    } = clauses;
    let mut must: Vec<Compiled> = must.into_iter().map(rewrite::Item::into_whole).collect();
    let mut should: Vec<Compiled> = should.into_iter().map(rewrite::Item::into_whole).collect();
    let required = !must.is_empty() || !filter.is_empty();
    let minimum = if required { minimum } else { minimum.max(1) };
    if filter.is_empty() && must_not.is_empty() {
        // One clause is left: Lucene replaces the `bool` by it.
        let left = match (must.len(), should.len()) {
            (1, 0) => Some(&mut must),
            (0, 1) => Some(&mut should),
            _ => None,
        };
        if let Some(left) = left {
            let clause = left.remove(0);
            if boost.to_bits() == 1.0_f32.to_bits() {
                return clause;
            }
            match rewrite::boosted(clause, boost) {
                Ok(clause) => return clause,
                Err(clause) => left.push(clause),
            }
        }
    }
    Box::new(SumBool {
        must,
        filter,
        must_not,
        should,
        minimum,
        boost,
        is_lone_filter,
        is_explained,
    })
}

/// A compiled `bool`.
/// Whether every document `query` matches gets the same score: a constant-score query, a column test, a join without
/// scores, or a `bool`
/// without `should` clauses whose `must` clauses all score constantly.
#[must_use]
pub fn constant_score(query: &dyn TantivyQuery) -> bool {
    if query.downcast_ref::<ConstScoreQuery>().is_some()
        || query.downcast_ref::<super::column::ColumnQuery>().is_some()
    {
        return true;
    }
    if let Some(gathered) = query.downcast_ref::<Gathered>() {
        return gathered.constant;
    }
    if let Some(told) = query.downcast_ref::<Told>() {
        return constant_score(told.query.as_ref());
    }
    query.downcast_ref::<SumBool>().is_some_and(|bool| {
        bool.should.is_empty()
            && bool
                .must
                .iter()
                .all(|clause| constant_score(clause.as_ref()))
    })
}

pub(super) struct SumBool {
    pub must: Vec<Compiled>,
    pub filter: Vec<Compiled>,
    pub must_not: Vec<Compiled>,
    pub should: Vec<Compiled>,
    pub minimum: usize,
    boost: f32,
    /// Whether it was asked for as one `filter` alone, which is a constant score of 0 to Lucene.
    is_lone_filter: bool,
    /// Whether an explanation shows its `filter` clauses.
    is_explained: bool,
}

impl SumBool {
    /// Whether it only asks for any of its `should` clauses.
    fn is_disjunction(&self) -> bool {
        self.must.is_empty()
            && self.filter.is_empty()
            && self.must_not.is_empty()
            && self.minimum == 1
            && self.boost.to_bits() == 1.0_f32.to_bits()
    }
}

impl Clone for SumBool {
    fn clone(&self) -> Self {
        let copy = |queries: &[Compiled]| queries.iter().map(|query| query.box_clone()).collect();
        Self {
            must: copy(&self.must),
            filter: copy(&self.filter),
            must_not: copy(&self.must_not),
            should: copy(&self.should),
            minimum: self.minimum,
            boost: self.boost,
            is_lone_filter: self.is_lone_filter,
            is_explained: self.is_explained,
        }
    }
}

impl std::fmt::Debug for SumBool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SumBool")
            .field("must", &self.must.len())
            .field("filter", &self.filter.len())
            .field("must_not", &self.must_not.len())
            .field("should", &self.should.len())
            .field("minimum", &self.minimum)
            .finish_non_exhaustive()
    }
}

impl TantivyQuery for SumBool {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let weights = |queries: &[Compiled]| -> tantivy::Result<Vec<Box<dyn Weight>>> {
            queries.iter().map(|query| query.weight(scoring)).collect()
        };
        Ok(Box::new(SumBoolWeight {
            must: weights(&self.must)?,
            filter: weights(&self.filter)?,
            must_not: weights(&self.must_not)?,
            should: weights(&self.should)?,
            minimum: self.minimum,
            boost: self.boost,
            told: if self.is_explained {
                told::filters(&self.must, &self.filter)
            } else {
                Vec::new()
            },
        }))
    }
}

struct SumBoolWeight {
    must: Vec<Box<dyn Weight>>,
    filter: Vec<Box<dyn Weight>>,
    must_not: Vec<Box<dyn Weight>>,
    should: Vec<Box<dyn Weight>>,
    minimum: usize,
    boost: f32,
    /// What an explanation calls the `filter` clauses.
    told: Vec<String>,
}

/// Every document of `weight`'s scorer in a segment, with its score, in document order.
pub(super) fn scores(
    weight: &dyn Weight,
    reader: &SegmentReader,
    boost: Score,
) -> tantivy::Result<Vec<(DocId, Score)>> {
    let mut scorer = weight.scorer(reader, boost)?;
    let mut out = Vec::new();
    let mut doc = scorer.doc();
    while doc != TERMINATED {
        out.push((doc, scorer.score()));
        doc = scorer.advance();
    }
    Ok(out)
}

/// Moves `scorer` to its first document at or after `target` and returns it; never moves it back.
pub(super) fn align(scorer: &mut dyn Scorer, target: DocId) -> DocId {
    if scorer.doc() < target {
        scorer.seek(target)
    } else {
        scorer.doc()
    }
}

impl SumBoolWeight {
    fn score_segment(
        &self,
        reader: &SegmentReader,
        boost: Score,
    ) -> tantivy::Result<SumBoolScorer> {
        let boost = boost * self.boost;
        let open = |weights: &[Box<dyn Weight>]| -> tantivy::Result<Vec<Box<dyn Scorer>>> {
            weights
                .iter()
                .map(|weight| weight.scorer(reader, boost))
                .collect()
        };
        let mut scorer = SumBoolScorer {
            has_lazy: false,
            must: open(&self.must)?,
            filter: open(&self.filter)?,
            must_not: open(&self.must_not)?,
            should: open(&self.should)?,
            minimum: self.minimum,
            doc: 0,
            score: 0.0,
        };
        scorer.has_lazy = [
            &scorer.must,
            &scorer.filter,
            &scorer.must_not,
            &scorer.should,
        ]
        .into_iter()
        .flatten()
        .any(|clause| is_lazy(clause.as_ref()));
        Ok(scorer)
    }
}

impl Weight for SumBoolWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let mut scorer = self.score_segment(reader, boost)?;
        if scorer.has_lazy {
            return Ok(Box::new(Postponed::new(scorer)));
        }
        scorer.next_from(0);
        Ok(Box::new(scorer))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.score_segment(reader, 1.0)?;
        if !scorer.is_match(doc) {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let score = scorer.score;
        let explanation = self.explanation(reader, doc, score);
        Ok(boosted::explained(explanation, self.boost))
    }
}

impl SumBoolWeight {
    /// Lucene's `BooleanWeight.explain` for a document that matches with `score`: the scoring clauses that match, and
    /// what it says of each `filter` clause, summed. Lucene rewrites some of them to one clause first, which then is
    /// its own explanation: a single one, a `filter` alone, and a `match_all` with only filters beside it.
    fn explanation(&self, reader: &SegmentReader, doc: DocId, score: Score) -> Explanation {
        let explain = |weights: &[Box<dyn Weight>]| -> Vec<Explanation> {
            weights
                .iter()
                .filter_map(|weight| weight.explain(reader, doc).ok())
                .collect()
        };
        let mut scoring = explain(&self.must);
        scoring.extend(explain(&self.should));
        let clauses = self.must.len() + self.should.len() + self.must_not.len();
        if let ([_], 1, []) = (scoring.as_slice(), clauses, self.told.as_slice()) {
            return scoring.remove(0);
        }
        let is_every = self.should.is_empty()
            && scoring
                .first()
                .is_some_and(|only| told::is_every(only) && !self.told.is_empty());
        if self.should.is_empty() && self.must_not.is_empty() {
            let name = told::joined(&self.told, &[], &[], 0);
            match (self.must.len(), self.told.len()) {
                (0, 1) => return told::constant(&name, 0.0),
                (1, _) if is_every => return told::constant(&name, score),
                _ => {}
            }
        }
        let mut sum = Explanation::new("sum of:", score);
        for clause in scoring {
            sum.add_detail(clause);
        }
        for name in &self.told {
            sum.add_detail(told::required(name.clone()));
        }
        sum
    }
}

pub(super) mod inline;
pub(super) mod lazy;
pub(super) mod rewrite;
mod scorer;
#[cfg(test)]
mod tests;
