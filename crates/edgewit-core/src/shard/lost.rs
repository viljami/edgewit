//! Indexing writes again that a failed commit took with it ([`crate::store::Store::lost_writes`]).

use std::io;

use crate::fields;

use super::Inner;

impl Inner {
    /// Leaves a write the store did not take to the next commit. The write is in the WAL, so it is acknowledged (D1),
    /// and in the live map, so it is read and given to the store again.
    pub(super) fn or_index_later(&mut self, indexed: io::Result<()>) {
        if let Err(err) = indexed {
            tracing::warn!("a write is indexed at the next refresh instead: {err}");
            self.store.lose_writer();
        }
    }

    /// Gives the store every write since the last commit again when it lost them, so the next commit holds what it says
    /// it holds and the WAL behind it can go (D5).
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure; the writes then stay lost to the store, and are given again the next time.
    pub(super) fn index_lost(&mut self) -> io::Result<()> {
        if !self.store.lost_writes() {
            return Ok(());
        }
        // The writer may be a dead one, or hold some of these writes already.
        self.store.lose_writer();
        for (id, doc) in &self.live {
            match doc {
                Some(doc) => {
                    let values = fields::indexed(&self.mappings, id, &doc.source);
                    self.store.put(id, doc, &values)?;
                }
                None => self.store.remove(id)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
