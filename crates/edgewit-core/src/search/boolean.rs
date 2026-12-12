//! `bool` as Lucene 10 scores it for OpenSearch 3 (ADR 0008, 0011): nested pure disjunctions are flattened into
//! their parent's `should` clauses (`BooleanQuery.rewrite`), the scores of `must` clauses and of matching `should`
//! clauses are each summed in `f64` and rounded to `f32` (conjunction and disjunction scorers), and the two sums
//! are added in `f32` (`ReqOptSumScorer`). `filter` and `must_not` add nothing.

use std::collections::{BTreeMap, BTreeSet};

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{
        AllQuery, ConstScoreQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer,
        Weight,
    },
};

use super::{
    bm25::{Scored, f32_of},
    compile::{Compiled, Context, compile},
    query::{Bool, Query},
};
use crate::error::IndexError;

/// Compiles a `bool` query.
///
/// # Errors
///
/// Those of its clauses.
pub fn boolean(ctx: &Context<'_>, query: &Bool) -> Result<Compiled, IndexError> {
    let required = !query.must.is_empty() || !query.filter.is_empty();
    let mut must = query
        .must
        .iter()
        .map(|clause| compile(clause, ctx))
        .collect::<Result<Vec<_>, _>>()?;
    let filter = query
        .filter
        .iter()
        .map(|clause| compile(clause, ctx))
        .collect::<Result<Vec<_>, _>>()?;
    let must_not = query
        .must_not
        .iter()
        .map(|clause| compile(clause, ctx))
        .collect::<Result<Vec<_>, _>>()?;
    let should_count = query.should.len();
    let minimum = match &query.minimum_should_match {
        Some(spec) => minimum_should_match(spec, should_count),
        None if required => 0,
        None => usize::from(should_count > 0),
    };
    let mut should = Vec::new();
    for clause in &query.should {
        match pure_disjunction(clause, ctx)? {
            Some(parts) if minimum <= 1 => should.extend(parts),
            _ => should.push(compile(clause, ctx)?),
        }
    }
    if !required && should_count == 0 {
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
            let mut parts = Vec::new();
            for clause in &inner.should {
                match pure_disjunction(clause, ctx)? {
                    Some(nested) => parts.extend(nested),
                    None => parts.push(compile(clause, ctx)?),
                }
            }
            Ok(Some(parts))
        }
        Query::Match(inner) => super::text::disjunction_parts(ctx, inner),
        Query::MultiMatch(inner) => {
            if let Some(summed) = super::multi_match::as_bool(ctx, inner) {
                return pure_disjunction(&Query::Bool(summed), ctx);
            }
            match super::multi_match::single_match(ctx, inner) {
                Some(single) => super::text::disjunction_parts(ctx, &single),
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

/// Every document of `weight`'s scorer in a segment, with its score.
pub(super) fn scores(
    weight: &dyn Weight,
    reader: &SegmentReader,
    boost: Score,
) -> tantivy::Result<BTreeMap<DocId, Score>> {
    let mut scorer = weight.scorer(reader, boost)?;
    let mut out = BTreeMap::new();
    let mut doc = scorer.doc();
    while doc != TERMINATED {
        out.insert(doc, scorer.score());
        doc = scorer.advance();
    }
    Ok(out)
}

impl SumBoolWeight {
    fn score_segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Scored> {
        let boost = boost * self.boost;
        let all = |weights: &[Box<dyn Weight>]| -> tantivy::Result<Vec<BTreeMap<DocId, Score>>> {
            weights
                .iter()
                .map(|weight| scores(weight.as_ref(), reader, boost))
                .collect()
        };
        let must = all(&self.must)?;
        let filter = all(&self.filter)?;
        let must_not = all(&self.must_not)?;
        let should = all(&self.should)?;
        let excluded: BTreeSet<DocId> = must_not
            .iter()
            .flat_map(|docs| docs.keys().copied())
            .collect();
        let required: Vec<&BTreeMap<DocId, Score>> = must.iter().chain(&filter).collect();
        let candidates: BTreeSet<DocId> = match required.split_first() {
            Some((first, rest)) => first
                .keys()
                .copied()
                .filter(|doc| rest.iter().all(|docs| docs.contains_key(doc)))
                .collect(),
            None => should
                .iter()
                .flat_map(|docs| docs.keys().copied())
                .collect(),
        };
        let mut docs = Vec::new();
        for doc in candidates {
            if excluded.contains(&doc) {
                continue;
            }
            let matched: Vec<Score> = should
                .iter()
                .filter_map(|docs| docs.get(&doc).copied())
                .collect();
            if matched.len() < self.minimum {
                continue;
            }
            let optional = (!matched.is_empty()).then(|| {
                f32_of(
                    matched
                        .iter()
                        .fold(0.0, |sum, &score| sum + f64::from(score)),
                )
            });
            let score = if required.is_empty() {
                optional.unwrap_or(0.0)
            } else {
                let req = f32_of(
                    must.iter()
                        .filter_map(|docs| docs.get(&doc))
                        .fold(0.0, |sum, &score| sum + f64::from(score)),
                );
                optional.map_or(req, |opt| req + opt)
            };
            docs.push((doc, score));
        }
        Ok(Scored::new(docs))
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
        Ok(Explanation::new("bool", scorer.score()))
    }
}

#[cfg(test)]
mod tests;
