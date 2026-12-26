//! Documents found while a query is compiled, with their scores, as a query of their own.

use std::sync::Arc;

use tantivy::{
    DocAddress, DocId, DocSet, Score, Searcher, SegmentOrdinal, SegmentReader, TantivyError,
    index::SegmentId,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{bm25::Scored, column::Columns};
use crate::{
    breaker::{self, Charge, Held},
    error::IndexError,
};

/// Documents of a segment with their scores.
type Matches = Vec<(DocId, Score)>;

/// Documents as they are found.
#[derive(Debug)]
pub struct Gathering {
    by: &'static str,
    ids: Option<String>,
    unboosted: bool,
    constant: bool,
    segments: Vec<(SegmentId, Matches)>,
    charge: Charge,
}

#[derive(Debug, Clone)]
pub struct Gathered {
    /// What found them, as `explain` shows it.
    by: &'static str,
    /// The field of the id that joined them with other documents.
    ids: Option<String>,
    /// Whether boosts leave the scores as they are.
    unboosted: bool,
    /// Whether all have the same score.
    pub constant: bool,
    /// The documents of each segment, in order.
    segments: Vec<(SegmentId, Arc<Matches>)>,
    /// The memory they take.
    _held: Arc<Held>,
}

impl Gathering {
    /// None yet, of the segments of `searcher`.
    #[must_use]
    pub fn new(searcher: &Searcher, by: &'static str) -> Self {
        let segments = searcher.segment_readers().iter();
        Self {
            by,
            ids: None,
            unboosted: false,
            constant: false,
            segments: segments
                .map(|reader| (reader.segment_id(), Vec::new()))
                .collect(),
            charge: Charge::new(),
        }
    }

    /// For documents that others joined by the id at `path`.
    #[must_use]
    pub fn joined(mut self, path: &str) -> Self {
        self.ids = Some(path.to_owned());
        self
    }

    /// For scores that no boost around them changes.
    #[must_use]
    pub const fn unboosted(mut self) -> Self {
        self.unboosted = true;
        self
    }

    /// For documents that all have the same score, when they are `constant`.
    #[must_use]
    pub const fn constant(mut self, constant: bool) -> Self {
        self.constant = constant;
        self
    }

    /// Adds a document. Those of a segment come in order, or [`Self::sort`] puts them there.
    pub fn add(&mut self, at: DocAddress, score: Score) {
        self.extend(at.segment_ord, std::iter::once((at.doc_id, score)));
    }

    /// Adds documents of a segment, as [`Self::add`] does.
    pub fn extend(&mut self, segment: SegmentOrdinal, found: impl Iterator<Item = (DocId, Score)>) {
        if let Some((_, docs)) = self.segments.get_mut(segment as usize)
            && !breaker::tripped()
        {
            let held = docs.capacity();
            docs.extend(found);
            breaker::grew((docs.capacity() - held) * size_of::<(DocId, Score)>());
        }
    }

    /// Puts the documents of each segment in order.
    pub fn sort(&mut self) {
        for (_, docs) in &mut self.segments {
            docs.sort_unstable_by_key(|(doc, _)| *doc);
        }
    }

    /// The query of the documents.
    ///
    /// # Errors
    ///
    /// The memory limit's.
    pub fn finish(self) -> Result<Gathered, IndexError> {
        self.charge.check(self.by)?;
        let segments = self.segments.into_iter();
        Ok(Gathered {
            by: self.by,
            ids: self.ids,
            unboosted: self.unboosted,
            constant: self.constant,
            segments: segments.map(|(id, docs)| (id, Arc::new(docs))).collect(),
            _held: Arc::new(self.charge.keep()),
        })
    }
}

impl Query for Gathered {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for Gathered {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let segment = reader.segment_id();
        let boost = if self.unboosted { 1.0 } else { boost };
        let docs = self.segments.iter().find(|(id, _)| *id == segment);
        let docs = docs.map(|(_, docs)| Arc::clone(docs)).unwrap_or_default();
        Ok(Box::new(Scored::shared(docs, boost)))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let Some(ids) = &self.ids else {
            return Ok(Explanation::new(self.by, scorer.score()));
        };
        let id = Columns::open(reader, ids)?.texts(doc).pop();
        Ok(Explanation::new_with_string(
            format!("A match, join value {}", id.unwrap_or_default()),
            scorer.score(),
        ))
    }
}

#[cfg(test)]
mod tests;
