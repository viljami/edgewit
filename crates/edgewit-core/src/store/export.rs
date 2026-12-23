//! Every committed document of a store, for copying a shard to a replica (ADR 0022).

use std::io;

use tantivy::{collector::DocSetCollector, query::AllQuery};

use super::{Store, StoredDoc};

impl Store {
    /// Every committed document with its id, in no particular order.
    ///
    /// # Errors
    ///
    /// Any tantivy failure, or a document without its stored fields.
    pub fn all_docs(&self) -> io::Result<Vec<(String, StoredDoc)>> {
        let searcher = self.reader.searcher();
        let found = searcher
            .search(&AllQuery, &DocSetCollector)
            .map_err(io::Error::other)?;
        found
            .into_iter()
            .map(|address| self.doc_at(&searcher, address))
            .collect()
    }

    /// The committed documents last written at `seq_no` or later, with their ids, in no particular order.
    ///
    /// # Errors
    ///
    /// Any tantivy failure, or a document without its stored fields.
    pub fn docs_since(&mut self, seq_no: u64) -> io::Result<Vec<(String, StoredDoc)>> {
        let searcher = self.reader.searcher();
        self.written_since(&searcher, seq_no)?
            .into_iter()
            .map(|(_, address)| self.doc_at(&searcher, address))
            .collect()
    }
}
