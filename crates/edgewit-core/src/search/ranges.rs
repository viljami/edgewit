//! The documents with a range that lies in a certain way to that of a query (ADR 0224). A document's ranges are one keyword,
//! which sorts by the start of its first range: the dictionary of a segment is read up to the last that may match.

use std::{ops::ControlFlow, sync::Arc};

use tantivy::{
    DocId, DocSet, Score, SegmentReader,
    query::{EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::column::{self, Columns, Ords, Test};
use crate::{ranges::Relation, stop::Pace};

#[derive(Debug, Clone)]
pub struct RangesQuery {
    path: String,
    /// The first and the last value of the query's range, as [`crate::ranges::End::code`] writes them.
    ends: [String; 2],
    relation: Relation,
}

impl RangesQuery {
    #[must_use]
    pub fn new(path: &str, ends: [String; 2], relation: Relation) -> Self {
        Self {
            path: path.to_owned(),
            ends,
            relation,
        }
    }

    /// Whether `ranges` match, or break when none that sorts after them does.
    fn holds(&self, ranges: &[u8]) -> ControlFlow<(), bool> {
        let [low, high] = self.ends.each_ref().map(String::as_bytes);
        if ranges.get(..high.len()).is_none_or(|first| first > high) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(self.relation.holds(ranges, [low, high]))
    }
}

impl Query for RangesQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for RangesQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let columns = Columns::open(reader, &self.path)?;
        let Some(column) = columns.only_text() else {
            return Ok(Box::new(EmptyScorer));
        };
        let mut stream = column.dictionary().stream()?;
        let mut ords = Ords::default();
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            match self.holds(stream.key()) {
                ControlFlow::Break(()) => break,
                ControlFlow::Continue(true) => ords.insert(stream.term_ord()),
                ControlFlow::Continue(false) => {}
            }
        }
        let test = Test::Ords(Arc::new(ords));
        Ok(column::scan(columns, test, reader.max_doc(), boost))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let matched = self.scorer(reader, 1.0)?.seek(doc) == doc;
        Ok(Explanation::new(
            "a range that lies so to that of the query",
            if matched { 1.0 } else { 0.0 },
        ))
    }
}
