//! Lucene's `DisjunctionMaxQuery`, as `multi_match` combines its fields (ADR 0011): a document scores its best
//! clause's score plus `tie_breaker` times the others', summed in `f64` and rounded to `f32` as Lucene does.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    bm25::{Scored, f32_of},
    boolean::scores,
    compile::{Compiled, Context},
    query::Query as Parsed,
};
use crate::error::IndexError;
use crate::stop::Pace;

/// `queries` on a shard, combined by their best score.
///
/// # Errors
///
/// Those of `queries`.
pub fn compile(
    ctx: &Context<'_>,
    queries: &[Parsed],
    tie_breaker: f32,
) -> Result<Compiled, IndexError> {
    Ok(Box::new(DisMax {
        queries: queries
            .iter()
            .map(|query| super::compile::compile(query, ctx))
            .collect::<Result<_, _>>()?,
        tie_breaker,
    }))
}

/// Documents matching any of `queries`, scored by the best of them.
pub struct DisMax {
    pub queries: Vec<Compiled>,
    pub tie_breaker: f32,
}

impl Clone for DisMax {
    fn clone(&self) -> Self {
        Self {
            queries: self.queries.iter().map(|query| query.box_clone()).collect(),
            tie_breaker: self.tie_breaker,
        }
    }
}

impl std::fmt::Debug for DisMax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DisMax")
            .field("queries", &self.queries.len())
            .field("tie_breaker", &self.tie_breaker)
            .finish()
    }
}

impl Query for DisMax {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(DisMaxWeight {
            weights: self
                .queries
                .iter()
                .map(|query| query.weight(scoring))
                .collect::<tantivy::Result<_>>()?,
            tie_breaker: self.tie_breaker,
        }))
    }
}

struct DisMaxWeight {
    weights: Vec<Box<dyn Weight>>,
    tie_breaker: f32,
}

impl DisMaxWeight {
    fn score_segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Scored> {
        // Every clause's (document, score) in clause order; a stable sort by document keeps that order per document.
        let mut matches = Vec::new();
        for weight in &self.weights {
            matches.extend(scores(weight.as_ref(), reader, boost)?);
        }
        if self.weights.len() > 1 {
            matches.sort_by_key(|(doc, _)| *doc);
        }
        let tie_breaker = f64::from(self.tie_breaker);
        let mut docs = Vec::new();
        for group in matches.chunk_by(|a, b| a.0 == b.0) {
            // The best score and the sum of the others, as Lucene's `DisjunctionMaxScorer`.
            let (mut max, mut others) = (0.0, 0.0);
            for &(_, score) in group {
                if score >= max {
                    others += f64::from(max);
                    max = score;
                } else {
                    others += f64::from(score);
                }
            }
            docs.push((group[0].0, combine(max, others, tie_breaker)));
        }
        Ok(Scored::new(docs))
    }
}

/// `(float) (max + others * tieBreaker)`.
fn combine(max: Score, others: f64, tie_breaker: f64) -> Score {
    f32_of(f64::from(max) + others * tie_breaker)
}

impl Weight for DisMaxWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.score_segment(reader, boost)?))
    }

    /// When only one clause matches anything in the segment, as when `multi_match` names a keyword field the text
    /// never equals, a document's score is that clause's alone (`max + 0 * tie_breaker`), so the clause skips what
    /// cannot beat `threshold` itself instead of every match being scored and merged.
    fn for_each_pruning(
        &self,
        threshold: Score,
        reader: &SegmentReader,
        callback: &mut dyn FnMut(DocId, Score) -> Score,
    ) -> tantivy::Result<()> {
        let mut live = Vec::with_capacity(self.weights.len());
        for weight in &self.weights {
            if weight.scorer(reader, 1.0)?.doc() != TERMINATED {
                live.push(weight);
            }
        }
        if let [only] = live.as_slice() {
            return only.for_each_pruning(threshold, reader, callback);
        }
        if live.is_empty() {
            return Ok(());
        }
        let mut scorer = self.score_segment(reader, 1.0)?;
        let mut threshold = threshold;
        let mut pace = Pace::default();
        let mut doc = scorer.doc();
        while doc != TERMINATED {
            let score = scorer.score();
            if score > threshold {
                threshold = callback(doc, score);
            }
            if pace.late() {
                break;
            }
            doc = scorer.advance();
        }
        Ok(())
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.score_segment(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new("dis_max", scorer.score()))
    }
}

#[cfg(test)]
mod tests;
