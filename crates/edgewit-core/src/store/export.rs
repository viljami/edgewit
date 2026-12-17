//! Every committed document of a store, for copying a shard to a replica (ADR 0022).

use std::io;

use tantivy::{TantivyDocument, collector::DocSetCollector, query::AllQuery, schema::Value};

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
        let mut docs = Vec::with_capacity(found.len());
        for address in found {
            let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
            let id = doc
                .get_first(self.id)
                .and_then(|value| value.as_str())
                .ok_or_else(|| io::Error::other("a document without an id in tantivy"))?
                .to_owned();
            docs.push((id, self.stored(&doc)?));
        }
        Ok(docs)
    }
}
