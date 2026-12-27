//! The order segments were written in, which Lucene's doc ids follow and tantivy's segment list does not (#134).

use std::{io, sync::PoisonError};

use tantivy::{Searcher, TantivyDocument, schema::Value};

use super::{SEQ_NO, View, schema};

impl View {
    /// Each segment's first global doc id, by `searcher`'s segment ordinal, with the segments in the order they were
    /// written: by the lowest `_seq_no` of their documents. Lucene's doc ids follow that order, so hits that tie on
    /// every sort key come out as OpenSearch orders them; tantivy lists segments in no fixed order (#134).
    ///
    /// # Errors
    ///
    /// When a segment's first document cannot be read.
    pub fn bases(&self, searcher: &Searcher) -> io::Result<Vec<u64>> {
        let readers = searcher.segment_readers();
        let mut known = self
            .first_seq_nos
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut firsts = Vec::with_capacity(readers.len());
        for reader in readers {
            let id = reader.segment_id();
            let first = if let Some(first) = known.get(&id) {
                *first
            } else {
                let first = if reader.max_doc() == 0 {
                    u64::MAX
                } else if schema::order_of(reader.schema()).is_some() {
                    // Its first document is the first to be sorted, not to be written.
                    let column = reader.fast_fields().u64(SEQ_NO);
                    column.map_err(io::Error::other)?.min_value()
                } else {
                    let doc: TantivyDocument = reader
                        .get_store_reader(0)?
                        .get(0)
                        .map_err(io::Error::other)?;
                    doc.get_first(self.seq_no)
                        .and_then(|value| value.as_u64())
                        .unwrap_or(u64::MAX)
                };
                known.insert(id, first);
                first
            };
            firsts.push(first);
        }
        known.retain(|id, _| readers.iter().any(|reader| reader.segment_id() == *id));
        let mut order: Vec<usize> = (0..readers.len()).collect();
        order.sort_by_key(|&ordinal| (firsts[ordinal], ordinal));
        let mut bases = vec![0; readers.len()];
        let mut base = 0;
        for ordinal in order {
            bases[ordinal] = base;
            base += u64::from(readers[ordinal].max_doc());
        }
        Ok(bases)
    }
}
