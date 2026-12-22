//! Every committed document of a store, for copying a shard to a replica (ADR 0022).

use std::{collections::HashMap, io};

use tantivy::{DocAddress, collector::DocSetCollector, query::AllQuery};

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

    /// The committed documents last written at `seq_no` or later, with their ids, in no particular order. Reads the
    /// stored documents one at a time and keeps only those. A segment whose documents are all older is not read again.
    ///
    /// # Errors
    ///
    /// Any tantivy failure, or a document without its stored fields.
    pub fn docs_since(&mut self, seq_no: u64) -> io::Result<Vec<(String, StoredDoc)>> {
        let searcher = self.reader.searcher();
        let mut docs = Vec::new();
        let mut newest = HashMap::new();
        for (segment, reader) in (0..).zip(searcher.segment_readers()) {
            let id = reader.segment_id();
            if let Some(older) = self.newest_seq_nos.get(&id).filter(|last| **last < seq_no) {
                newest.insert(id, *older);
                continue;
            }
            let mut last = 0;
            for doc in reader.doc_ids_alive() {
                let (id, doc) = self.doc_at(&searcher, DocAddress::new(segment, doc))?;
                last = last.max(doc.seq_no);
                if doc.seq_no >= seq_no {
                    docs.push((id, doc));
                }
            }
            newest.insert(id, last);
        }
        self.newest_seq_nos = newest;
        Ok(docs)
    }
}
