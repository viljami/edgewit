//! A compiled clause that times what it does.

use std::sync::Arc;

use tantivy::{
    DocId, DocSet, Score, SeekDangerResult, SegmentReader,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::clocks::Clocks;
use crate::search::compile::Compiled;

/// The kinds of work of a clause, as Lucene names them. `create_weight` has what compiling it took too: Edgewit finds
/// the words of a pattern, or the objects of a `nested` query, there.
pub const WORK: [&str; 5] = [
    "create_weight",
    "build_scorer",
    "next_doc",
    "advance",
    "score",
];
pub const CREATE_WEIGHT: usize = 0;
const BUILD_SCORER: usize = 1;
const NEXT_DOC: usize = 2;
const ADVANCE: usize = 3;
const SCORE: usize = 4;

pub type Spent = Arc<Clocks<5>>;

#[derive(Debug)]
pub struct Timed {
    pub query: Compiled,
    pub spent: Spent,
}

impl Clone for Timed {
    fn clone(&self) -> Self {
        Self {
            query: self.query.box_clone(),
            spent: Arc::clone(&self.spent),
        }
    }
}

impl Query for Timed {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let weight = self
            .spent
            .time(CREATE_WEIGHT, || self.query.weight(scoring))?;
        Ok(Box::new(TimedWeight {
            weight,
            spent: Arc::clone(&self.spent),
        }))
    }
}

struct TimedWeight {
    weight: Box<dyn Weight>,
    spent: Spent,
}

impl Weight for TimedWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let scorer = self
            .spent
            .time(BUILD_SCORER, || self.weight.scorer(reader, boost))?;
        Ok(Box::new(TimedScorer {
            scorer,
            spent: Arc::clone(&self.spent),
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        self.weight.explain(reader, doc)
    }
}

struct TimedScorer {
    scorer: Box<dyn Scorer>,
    spent: Spent,
}

impl DocSet for TimedScorer {
    fn advance(&mut self) -> DocId {
        self.spent.time(NEXT_DOC, || self.scorer.advance())
    }

    fn seek(&mut self, target: DocId) -> DocId {
        self.spent.time(ADVANCE, || self.scorer.seek(target))
    }

    fn seek_danger(&mut self, target: DocId) -> SeekDangerResult {
        self.spent.time(ADVANCE, || self.scorer.seek_danger(target))
    }

    fn doc(&self) -> DocId {
        self.scorer.doc()
    }

    fn size_hint(&self) -> u32 {
        self.scorer.size_hint()
    }

    fn cost(&self) -> u64 {
        self.scorer.cost()
    }
}

impl Scorer for TimedScorer {
    fn score(&mut self) -> Score {
        self.spent.time(SCORE, || self.scorer.score())
    }
}
