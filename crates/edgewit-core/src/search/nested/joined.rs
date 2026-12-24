//! The documents of a `nested` query, each with the scores of its objects made one, as Lucene's
//! `ToParentBlockJoinQuery` makes it.

use tantivy::{DocAddress, DocId, Score, Searcher};

use super::{ScoreMode, objects::Objects};
use crate::search::{bm25::f32_of, gathered::Gathering};

pub struct Joined {
    score_mode: ScoreMode,
    boost: f32,
    pub documents: Gathering,
}

impl Joined {
    pub fn new(searcher: &Searcher, score_mode: ScoreMode, boost: f32) -> Self {
        Self {
            score_mode,
            boost,
            documents: Gathering::new(searcher, "nested"),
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
        self.documents.add(at, score * self.boost);
    }
}

impl ScoreMode {
    /// One score of those of a document's objects, of which there is at least one.
    pub(in crate::search) fn join(self, scores: impl ExactSizeIterator<Item = Score>) -> Score {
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
