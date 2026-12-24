//! The documents with one of some texts in the column of a `keyword` field, for a field that has no terms (ADR 0231).

use std::sync::Arc;

use tantivy::{
    DocId, Score, SegmentReader, TantivyError,
    query::{EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{Columns, Ords, Test, scan};

/// Documents with one of `texts` at `path`; every match scores 1.
#[derive(Debug, Clone)]
pub struct Among {
    pub path: String,
    pub texts: Arc<[String]>,
}

impl Query for Among {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for Among {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let columns = Columns::open(reader, &self.path)?;
        let Some(column) = columns.only_text() else {
            return Ok(Box::new(EmptyScorer));
        };
        let mut ords = Ords::default();
        let mut any = false;
        for text in &*self.texts {
            if let Some(ord) = column.dictionary().term_ord(text)? {
                ords.insert(ord);
                any = true;
            }
        }
        if !any {
            return Ok(Box::new(EmptyScorer));
        }
        let test = Test::Ords(Arc::new(ords));
        Ok(scan(columns, test, reader.max_doc(), boost))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        if self.scorer(reader, 1.0)?.seek(doc) != doc {
            let reason = format!("document {doc} does not match");
            return Err(TantivyError::InvalidArgument(reason));
        }
        Ok(Explanation::new("a text of the column is among these", 1.0))
    }
}

#[cfg(test)]
mod tests;
