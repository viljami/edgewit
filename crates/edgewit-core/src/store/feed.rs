//! The documents a change feed reads (ADR 0074): those whose last write is at or after a `_seq_no`.

use std::io;

use tantivy::{
    DocAddress, Searcher, TantivyDocument, collector::DocSetCollector, query::AllQuery,
    schema::Value,
};

use super::{Store, StoredDoc};

impl Store {
    /// The documents of `searcher` whose `_seq_no` is `from` or more, as their `_seq_no` and address, in no
    /// particular order. Reads every stored document: `_seq_no` is not indexed yet.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn written_since(
        &self,
        searcher: &Searcher,
        from: u64,
    ) -> io::Result<Vec<(u64, DocAddress)>> {
        let found = searcher
            .search(&AllQuery, &DocSetCollector)
            .map_err(io::Error::other)?;
        let mut since = Vec::new();
        for address in found {
            let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
            let seq_no = doc.get_first(self.seq_no).and_then(|value| value.as_u64());
            if let Some(seq_no) = seq_no.filter(|seq_no| *seq_no >= from) {
                since.push((seq_no, address));
            }
        }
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
