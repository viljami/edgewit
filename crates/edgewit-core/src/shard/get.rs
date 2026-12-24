//! One document by its id, as the last acknowledged write left it (D6: real-time).

use std::io;

use super::Shard;
use crate::{
    fields,
    store::{StoredDoc, ignored},
};

impl Shard {
    /// Document `id` as the last acknowledged write left it.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn get(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        self.lock().current(id)
    }

    /// [`Shard::get`], with the document's `_ignored`: the fields with values that did not fit them.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn get_shown(&self, id: &str) -> io::Result<Option<(StoredDoc, Vec<String>)>> {
        let inner = self.lock();
        let Some(doc) = inner.live.get(id) else {
            return inner.store.lookup_shown(id);
        };
        Ok(doc.clone().map(|doc| {
            let names = fields::ignored(&inner.mappings, &doc.source);
            (doc, ignored::in_order(names))
        }))
    }

    /// [`Shard::get_shown`] as the last refresh left the document, without the writes since (`realtime=false`).
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn get_refreshed(&self, id: &str) -> io::Result<Option<(StoredDoc, Vec<String>)>> {
        self.lock().store.lookup_shown(id)
    }
}
