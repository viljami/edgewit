//! The documents of a `nested` query, each with the scores of its objects made one, as Lucene's
//! `ToParentBlockJoinQuery` makes it.

use std::sync::Arc;

use tantivy::{
    DocAddress, DocId, DocSet, Score, Searcher, SegmentReader, TantivyError,
    index::SegmentId,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{ScoreMode, objects::Objects};
use crate::search::bm25::{Scored, f32_of};

/// Documents of a segment with their scores.
type Matches = Vec<(DocId, Score)>;

#[derive(Debug, Clone)]
pub struct Joined {
    score_mode: ScoreMode,
    boost: f32,
    /// The matches of each segment, in order.
    segments: Vec<(SegmentId, Arc<Matches>)>,
}

impl Joined {
    pub fn new(searcher: &Searcher, score_mode: ScoreMode, boost: f32) -> Self {
        let segments = searcher.segment_readers().iter();
        Self {
            score_mode,
            boost,
            segments: segments
                .map(|reader| (reader.segment_id(), Arc::default()))
                .collect(),
        }
    }

    /// Adds the documents of `matches`, which are some of `objects` in order. All matches of a document come at once.
    pub fn add(&mut self, objects: &Objects, matches: &[(DocId, Score)]) {
        for of_one in matches.chunk_by(|a, b| objects.parent(a.0) == objects.parent(b.0)) {
            let score = self.score_mode.join(of_one.iter().map(|(_, score)| *score));
            self.push(objects.parent(of_one[0].0), score);
        }
    }

    /// Adds the document at `at`, whose objects score `score` together.
    pub fn push(&mut self, at: DocAddress, score: Score) {
        if let Some((_, docs)) = self.segments.get_mut(at.segment_ord as usize) {
            Arc::make_mut(docs).push((at.doc_id, score * self.boost));
        }
    }

    /// Puts the documents in order once all are added.
    pub fn sort(&mut self) {
        for (_, docs) in &mut self.segments {
            Arc::make_mut(docs).sort_unstable_by_key(|(doc, _)| *doc);
        }
    }
}

impl ScoreMode {
    /// One score of those of a document's objects, of which there is at least one.
    pub fn join(self, scores: impl ExactSizeIterator<Item = Score>) -> Score {
        let count = scores.len().to_string().parse().unwrap_or(1.0);
        match self {
            Self::Avg => f32_of(scores.map(f64::from).sum::<f64>() / count),
            Self::Sum => f32_of(scores.map(f64::from).sum()),
            Self::Min => scores.fold(f32::INFINITY, f32::min),
            Self::Max => scores.fold(f32::NEG_INFINITY, f32::max),
            Self::None => 0.0,
        }
    }
}

impl Query for Joined {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for Joined {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let segment = reader.segment_id();
        let docs = self.segments.iter().find(|(id, _)| *id == segment);
        let docs = docs.into_iter().flat_map(|(_, docs)| docs.iter());
        Ok(Box::new(Scored::new(
            docs.map(|(doc, score)| (*doc, score * boost)).collect(),
        )))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new("nested", scorer.score()))
    }
}
