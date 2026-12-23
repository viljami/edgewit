//! `bool` as Lucene 10 scores it for OpenSearch 3 (ADR 0008, 0011): nested pure disjunctions are flattened into
//! their parent's `should` clauses (`BooleanQuery.rewrite`), the scores of `must` clauses and of matching `should`
//! clauses are each summed in `f64` and rounded to `f32` (conjunction and disjunction scorers), and the two sums
//! are added in `f32` (`ReqOptSumScorer`). `filter` and `must_not` add nothing.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{
        AllQuery, ConstScoreQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer,
        Weight,
    },
};

use super::{
    bm25::f32_of,
    compile::{Compiled, Context, compile},
    multi_match::Type,
    nested::candidates,
    query::{Bool, Query},
};
use crate::error::IndexError;
use crate::stop::Pace;

/// Compiles a `bool` query.
///
/// # Errors
///
/// Those of its clauses.
pub fn boolean(ctx: &Context<'_>, query: &Bool) -> Result<Compiled, IndexError> {
    let clauses = [&query.must, &query.must_not, &query.should, &query.filter];
    super::limits::check_clauses(ctx, clauses.map(Vec::len).iter().sum())?;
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
                let parts = pure_disjunction(clause, ctx)?;
                let whole = match (clause, &parts) {
                    (Query::Bool(_), Some(_)) => None,
                    _ => Some(compile(clause, ctx)?),
                };
                Ok(rewrite::Item { whole, parts })
            })
            .collect()
    };
    let filter = query
        .filter
        .iter()
        .map(|clause| compile(clause, unscored))
        .collect::<Result<Vec<_>, _>>()?;
    let must_not = query
        .must_not
        .iter()
        .map(|clause| compile(clause, unscored))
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
            .map_or(0, |spec| minimum_should_match(spec, should_count)),
    };
    clauses.rewrite();
    let rewrite::Clauses {
        must,
        filter,
        must_not,
        should,
        minimum,
    } = clauses;
    let mut must: Vec<Compiled> = must.into_iter().map(rewrite::Item::into_whole).collect();
    let should: Vec<Compiled> = should.into_iter().map(rewrite::Item::into_whole).collect();
    let required = !must.is_empty() || !filter.is_empty();
    let minimum = if query.minimum_should_match.is_some() || required {
        minimum
    } else {
        usize::from(!should.is_empty())
    };
    if !asked_required && should_count == 0 {
        // Only `must_not`, or nothing: every other document matches, scoring 0 or (for `{}`) 1.
        let score = if query.must_not.is_empty() { 1.0 } else { 0.0 };
        must.push(Box::new(ConstScoreQuery::new(Box::new(AllQuery), score)));
    }
    Ok(Box::new(SumBool {
        must,
        filter,
        must_not,
        should,
        minimum,
        boost: query.boost,
    }))
}

/// The clauses Lucene's rewrite inlines into a parent's `should` when `query` is a pure disjunction: a `bool` of only
/// `should` clauses with at most one required and no boost, or a `match` that is one on its text field.
fn pure_disjunction(query: &Query, ctx: &Context<'_>) -> Result<Option<Vec<Compiled>>, IndexError> {
    match query {
        Query::Bool(inner)
            if inner.must.is_empty()
                && inner.filter.is_empty()
                && inner.must_not.is_empty()
                && !inner.should.is_empty()
                && inner.boost.to_bits() == 1.0_f32.to_bits()
                && inner
                    .minimum_should_match
                    .as_deref()
                    .is_none_or(|spec| minimum_should_match(spec, inner.should.len()) <= 1) =>
        {
            super::limits::check_clauses(ctx, inner.should.len())?;
            let mut parts = Vec::new();
            for clause in &inner.should {
                match pure_disjunction(clause, ctx)? {
                    Some(nested) => parts.extend(nested),
                    None => parts.push(compile(clause, ctx)?),
                }
            }
            Ok(Some(parts))
        }
        Query::Match(inner) => match super::by_word::by_word(ctx.mappings, inner) {
            Some(words) => match pure_disjunction(&words, ctx) {
                Err(_) if inner.lenient => Ok(None),
                parts => parts,
            },
            None => super::text::disjunction_parts(ctx, inner),
        },
        Query::MultiMatch(inner) if inner.kind == Type::CrossFields => {
            pure_disjunction(&super::cross_fields::rewrite(ctx.mappings, inner), ctx)
        }
        Query::MultiMatch(inner) => {
            if let Some(summed) = super::multi_match::as_bool(ctx, inner) {
                return pure_disjunction(&Query::Bool(summed), ctx);
            }
            match super::multi_match::single_match(ctx, inner) {
                Some(single) => pure_disjunction(&Query::Match(single), ctx),
                None => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// How many `should` clauses of `count` must match: a whole number, or a percentage, negative counting down from all.
/// As OpenSearch's `Queries.calculateMinShouldMatch`, it may exceed `count`, and then nothing matches.
#[must_use]
pub fn minimum_should_match(spec: &str, count: usize) -> usize {
    let spec = spec.trim();
    let count_i = i64::try_from(count).unwrap_or(i64::MAX);
    let wanted = if let Some(percent) = spec.strip_suffix('%') {
        let percent: i64 = percent.trim().parse().unwrap_or(0);
        let part = count_i * percent.abs() / 100;
        if percent < 0 { count_i - part } else { part }
    } else {
        let n: i64 = spec.parse().unwrap_or(0);
        if n < 0 { count_i + n } else { n }
    };
    usize::try_from(wanted.max(0)).unwrap_or(usize::MAX)
}

/// A compiled `bool`.
/// Whether every document `query` matches gets the same score: a constant-score query, a column test, or a `bool`
/// without `should` clauses whose `must` clauses all score constantly.
#[must_use]
pub fn constant_score(query: &dyn TantivyQuery) -> bool {
    if query.downcast_ref::<ConstScoreQuery>().is_some()
        || query.downcast_ref::<super::column::ColumnQuery>().is_some()
    {
        return true;
    }
    query.downcast_ref::<SumBool>().is_some_and(|bool| {
        bool.should.is_empty()
            && bool
                .must
                .iter()
                .all(|clause| constant_score(clause.as_ref()))
    })
}

struct SumBool {
    must: Vec<Compiled>,
    filter: Vec<Compiled>,
    must_not: Vec<Compiled>,
    should: Vec<Compiled>,
    minimum: usize,
    boost: f32,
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
fn align(scorer: &mut dyn Scorer, target: DocId) -> DocId {
    if scorer.doc() < target {
        scorer.seek(target)
    } else {
        scorer.doc()
    }
}

/// The first document at or after `target` that every scorer of `must` and `filter` matches.
fn conjunction(
    must: &mut [Box<dyn Scorer>],
    filter: &mut [Box<dyn Scorer>],
    mut target: DocId,
) -> DocId {
    let mut pace = Pace::default();
    loop {
        if pace.late() {
            return TERMINATED;
        }
        let mut agreed = true;
        for scorer in must.iter_mut().chain(filter.iter_mut()) {
            let doc = align(scorer.as_mut(), target);
            if doc > target {
                target = doc;
                agreed = false;
            }
        }
        if agreed || target == TERMINATED {
            return target;
        }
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
            must: open(&self.must)?,
            filter: open(&self.filter)?,
            must_not: open(&self.must_not)?,
            should: open(&self.should)?,
            minimum: self.minimum,
            doc: 0,
            score: 0.0,
        };
        scorer.next_from(0);
        Ok(scorer)
    }
}

/// A `bool` query's matches in one segment, found one at a time as the collector asks: a collector that stops early
/// stops the clauses too.
struct SumBoolScorer {
    must: Vec<Box<dyn Scorer>>,
    filter: Vec<Box<dyn Scorer>>,
    must_not: Vec<Box<dyn Scorer>>,
    should: Vec<Box<dyn Scorer>>,
    minimum: usize,
    doc: DocId,
    score: Score,
}

impl SumBoolScorer {
    /// Moves to the first match at or after `target`, with its score.
    fn next_from(&mut self, mut target: DocId) -> DocId {
        let required = !self.must.is_empty() || !self.filter.is_empty();
        let mut pace = Pace::default();
        loop {
            // The next candidate: every required clause matches it, or else some `should` clause does.
            let doc = if required {
                conjunction(&mut self.must, &mut self.filter, target)
            } else {
                self.should
                    .iter_mut()
                    .map(|scorer| align(scorer.as_mut(), target))
                    .min()
                    .unwrap_or(TERMINATED)
            };
            if doc == TERMINATED || pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            target = doc + 1;
            if self
                .must_not
                .iter_mut()
                .any(|scorer| align(scorer.as_mut(), doc) == doc)
            {
                continue;
            }
            let (mut matched, mut optional) = (0, 0.0);
            for scorer in &mut self.should {
                if align(scorer.as_mut(), doc) == doc {
                    matched += 1;
                    optional += f64::from(scorer.score());
                }
            }
            if matched < self.minimum {
                continue;
            }
            let optional = (matched > 0).then(|| f32_of(optional));
            self.score = if required {
                let req = f32_of(
                    self.must
                        .iter_mut()
                        .fold(0.0, |sum, scorer| sum + f64::from(scorer.score())),
                );
                optional.map_or(req, |opt| req + opt)
            } else {
                optional.unwrap_or(0.0)
            };
            self.doc = doc;
            return doc;
        }
    }
}

impl DocSet for SumBoolScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.next_from(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.next_from(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let required = self
            .must
            .iter()
            .chain(&self.filter)
            .map(DocSet::size_hint)
            .min();
        required.unwrap_or_else(|| {
            self.should
                .iter()
                .map(DocSet::size_hint)
                .fold(0, u32::saturating_add)
        })
    }
}

impl Scorer for SumBoolScorer {
    fn score(&mut self) -> Score {
        self.score
    }
}

impl Weight for SumBoolWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.score_segment(reader, boost)?))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.score_segment(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(self.explanation(reader, doc, scorer.score()))
    }
}

impl SumBoolWeight {
    /// Lucene's `BooleanWeight.explain` for a document that matches with `score`: the scoring clauses that match,
    /// summed, or with none the required clauses' match; a single clause is its own explanation, as Lucene
    /// rewrites a `bool` of one clause to it.
    fn explanation(&self, reader: &SegmentReader, doc: DocId, score: Score) -> Explanation {
        let explain = |weights: &[Box<dyn Weight>]| -> Vec<Explanation> {
            weights
                .iter()
                .filter_map(|weight| weight.explain(reader, doc).ok())
                .collect()
        };
        let mut scoring = explain(&self.must);
        scoring.extend(explain(&self.should));
        let clauses = self.must.len() + self.should.len() + self.filter.len() + self.must_not.len();
        if clauses == 1 && scoring.len() == 1 && self.boost.to_bits() == 1.0_f32.to_bits() {
            return scoring.remove(0);
        }
        if scoring.is_empty() && clauses == 1 {
            // A lone `filter`: Lucene shows the clause scoring 0, which [`super::explain`] describes.
            return Explanation::new("filter", 0.0);
        }
        if scoring.is_empty() {
            let mut matched = Explanation::new("match on required clause, product of:", score);
            matched.add_const("# clause", 0.0);
            for clause in explain(&self.filter) {
                matched.add_detail(clause);
            }
            return matched;
        }
        let mut sum = Explanation::new("sum of:", score);
        for clause in scoring {
            sum.add_detail(clause);
        }
        sum
    }
}

mod rewrite;
#[cfg(test)]
mod tests;
