//! `_close` and `_open`.

use super::Engine;
use crate::error::IndexError;

impl Engine {
    /// Closes the open indices `expr` resolves to: commits their writes, marks them closed in one catalog commit and
    /// lets go of their shards. Answers the names it closed, sorted; already closed ones are left out.
    ///
    /// # Errors
    ///
    /// Those of [`crate::catalog::Catalog::resolve_to_close`], or a tantivy, WAL or catalog failure.
    pub fn close(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        let names: Vec<String> = self
            .catalog
            .resolve_to_close(expr)?
            .into_iter()
            .filter(|name| self.catalog.get(name).is_some_and(|meta| !meta.closed))
            .collect();
        let uuids: Vec<String> = names
            .iter()
            .filter_map(|name| self.catalog.get(name))
            .map(|meta| meta.uuid)
            .collect();
        let open: Vec<_> = self
            .read_shards()
            .iter()
            .filter(|((uuid, _), _)| uuids.contains(uuid))
            .map(|(_, shard)| std::sync::Arc::clone(shard))
            .collect();
        for shard in open {
            shard.refresh()?;
        }
        self.catalog.update(&names, |meta| {
            meta.closed = true;
            Ok(())
        })?;
        self.write_shards()
            .retain(|(uuid, _), _| !uuids.contains(uuid));
        Ok(names)
    }

    /// Opens the indices `expr` resolves to; their shards open again on the next request.
    ///
    /// # Errors
    ///
    /// Those of [`crate::catalog::Catalog::resolve`], or a catalog failure.
    pub fn open(&self, expr: &str) -> Result<(), IndexError> {
        let names = self.catalog.resolve(expr)?;
        self.catalog.update(&names, |meta| {
            meta.closed = false;
            Ok(())
        })
    }
}
