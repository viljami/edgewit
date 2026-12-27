//! A [`TextQuery`] where no score is asked for: it reads neither how often a document has its words nor how long the text
//! is, unless a phrase needs positions.

use tantivy::{
    DocId, Score, SegmentReader,
    query::{Explanation, Scorer, Weight},
    schema::IndexRecordOption,
};

use super::{TextQuery, scorer::TextScorer};

#[derive(Debug)]
pub(super) struct Matching(pub TextQuery);

impl Weight for Matching {
    fn scorer(&self, reader: &SegmentReader, _: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let query = &self.0;
        Ok(Box::new(TextScorer::new(
            query.clause_docs_with(reader, 0.0, IndexRecordOption::Basic)?,
            query.minimum,
            None,
            &[0.0; 256],
        )))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        self.0.explain(reader, doc)
    }
}
