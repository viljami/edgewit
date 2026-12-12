//! Lucene's `DisjunctionMaxQuery`, as `multi_match` combines its fields (ADR 0011): a document scores its best
//! clause's score plus `tie_breaker` times the others', summed in `f64` and rounded to `f32` as Lucene does.

use std::collections::BTreeMap;

use tantivy::{
    DocId, DocSet, Score, SegmentReader,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    bm25::{Scored, f32_of},
    boolean::scores,
    compile::Compiled,
};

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
        // Per document: the best score and the sum of the others, as Lucene's `DisjunctionMaxScorer`.
        let mut docs: BTreeMap<DocId, (Score, f64)> = BTreeMap::new();
        for weight in &self.weights {
            for (doc, score) in scores(weight.as_ref(), reader, boost)? {
                let (max, others) = docs.entry(doc).or_insert((0.0, 0.0));
                if score >= *max {
                    *others += f64::from(*max);
                    *max = score;
                } else {
                    *others += f64::from(score);
                }
            }
        }
        let tie_breaker = f64::from(self.tie_breaker);
        Ok(Scored::new(
            docs.into_iter()
                .map(|(doc, (max, others))| (doc, combine(max, others, tie_breaker)))
                .collect(),
        ))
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
