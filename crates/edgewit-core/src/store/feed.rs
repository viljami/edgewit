//! The documents a change feed reads (ADR 0074): those whose last write is at or after a `_seq_no`.

use std::{collections::HashMap, io};

use tantivy::{
    DocAddress, Searcher, SegmentReader, TantivyDocument,
    columnar::{Cardinality, Column},
    schema::Value,
};

use super::{SEQ_NO, Store, StoredDoc};

impl Store {
    /// The documents of `searcher` whose `_seq_no` is `from` or more, as their `_seq_no` and address, in no
    /// particular order. Reads the segments' `_seq_no` columns (ADR 0171). A segment without a whole one, of an index
    /// made before there were any, has its stored documents read, unless an earlier read found them all older.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn written_since(
        &mut self,
        searcher: &Searcher,
        from: u64,
    ) -> io::Result<Vec<(u64, DocAddress)>> {
        let mut since = Vec::new();
        let mut newest = HashMap::new();
        for (segment, reader) in (0..).zip(searcher.segment_readers()) {
            if let Some(column) = column(reader) {
                if column.max_value() >= from {
                    since.extend(
                        reader
                            .doc_ids_alive()
                            .filter_map(|doc| Some((column.first(doc)?, doc)))
                            .filter(|(seq_no, _)| *seq_no >= from)
                            .map(|(seq_no, doc)| (seq_no, DocAddress::new(segment, doc))),
                    );
                }
                continue;
            }
            let id = reader.segment_id();
            if let Some(older) = self.newest_seq_nos.get(&id).filter(|last| **last < from) {
                newest.insert(id, *older);
                continue;
            }
            let mut last = 0;
            for doc in reader.doc_ids_alive() {
                let address = DocAddress::new(segment, doc);
                let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
                let seq_no = doc.get_first(self.seq_no).and_then(|value| value.as_u64());
                let seq_no = seq_no
                    .ok_or_else(|| io::Error::other("a document is incomplete in tantivy"))?;
                last = last.max(seq_no);
                if seq_no >= from {
                    since.push((seq_no, address));
                }
            }
            newest.insert(id, last);
        }
        self.newest_seq_nos = newest;
        Ok(since)
    }

    /// The document at `address` in `searcher`, with its id.
    ///
    /// # Errors
    ///
    /// Any tantivy failure, or a document without its stored fields.
    pub fn doc_at(
        &self,
        searcher: &Searcher,
        address: DocAddress,
    ) -> io::Result<(String, StoredDoc)> {
        let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
        let id = doc
            .get_first(self.id)
            .and_then(|value| value.as_str())
            .ok_or_else(|| io::Error::other("a document without an id in tantivy"))?
            .to_owned();
        Ok((id, self.stored(&doc)?))
    }
}

/// The segment's `_seq_no` column, when it has one for every document. A segment merged from one with a column and one
/// without has gaps.
fn column(reader: &SegmentReader) -> Option<Column<u64>> {
    let column = reader.fast_fields().u64(SEQ_NO).ok()?;
    (column.get_cardinality() == Cardinality::Full).then_some(column)
}

#[cfg(test)]
mod tests;
