//! A segment's matches gathered with their scores, read back in document order.

use std::sync::Arc;

use tantivy::{DocId, DocSet, Score, TERMINATED, query::Scorer};

/// Documents and their scores, in order.
pub struct Scored {
    docs: Arc<Vec<(DocId, Score)>>,
    /// What every score is multiplied by.
    boost: Score,
    at: usize,
}

impl Scored {
    #[must_use]
    pub fn new(docs: Vec<(DocId, Score)>) -> Self {
        Self::shared(Arc::new(docs), 1.0)
    }

    /// Of documents that others read too, with their scores multiplied by `boost`.
    #[must_use]
    pub const fn shared(docs: Arc<Vec<(DocId, Score)>>, boost: Score) -> Self {
        Self { docs, boost, at: 0 }
    }
}

impl DocSet for Scored {
    fn advance(&mut self) -> DocId {
        self.at += 1;
        self.doc()
    }

    fn doc(&self) -> DocId {
        self.docs.get(self.at).map_or(TERMINATED, |(doc, _)| *doc)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        let rest = self.docs.get(self.at..).unwrap_or_default();
        self.at += rest.partition_point(|(doc, _)| *doc < target);
        self.doc()
    }

    fn size_hint(&self) -> u32 {
        u32::try_from(self.docs.len()).unwrap_or(u32::MAX)
    }
}

impl Scorer for Scored {
    fn score(&mut self) -> Score {
        self.docs
            .get(self.at)
            .map_or(0.0, |(_, score)| score * self.boost)
    }
}
