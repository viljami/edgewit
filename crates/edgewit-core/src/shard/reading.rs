//! What a search asks of a shard. None of it takes the shard's lock, which a write holds while it syncs the WAL and a
//! refresh while it commits (#329).

use std::sync::{Arc, MutexGuard, PoisonError};

use super::Shard;
use crate::{catalog::IndexMeta, mapping::Mappings, slow_log::writes::SlowWrites};

impl Shard {
    /// Indexes the next writes with `mappings`, the index's mappings as they are now (`PUT /{index}/_mapping` adds
    /// fields; documents written before keep only the fields mapped then, as in OpenSearch).
    pub fn use_mappings(&self, mappings: &Mappings) {
        let mut current = self.current_mappings();
        if **current != *mappings {
            *current = Arc::new(mappings.clone());
        }
    }

    /// Logs the next writes as the settings of `meta`, the shard's index, say now.
    pub fn use_slow_log(&self, meta: &IndexMeta) {
        let log = SlowWrites::of(meta);
        let mut current = self.slow.lock().unwrap_or_else(PoisonError::into_inner);
        if current.as_deref() != log.as_ref() {
            *current = log.map(Arc::new);
        }
    }

    pub(super) fn slow_writes(&self) -> Option<Arc<SlowWrites>> {
        let current = self.slow.lock().unwrap_or_else(PoisonError::into_inner);
        current.clone()
    }

    /// A searcher on the last refresh (D6: search sees refreshed writes only), or the one a scroll or point in time
    /// pinned when the search runs in one ([`crate::search::pinned`]).
    #[must_use]
    pub fn searcher(&self) -> tantivy::Searcher {
        crate::search::pinned::get(&self.dir).unwrap_or_else(|| self.view.searcher())
    }

    /// This shard's searcher on the last refresh, to pin for a scroll or point in time, by its directory.
    #[must_use]
    pub fn pin(&self) -> (std::path::PathBuf, tantivy::Searcher) {
        (self.dir.clone(), self.view.searcher())
    }

    /// Each segment's first global doc id in `searcher`, with the segments in the order they were written (#134).
    ///
    /// # Errors
    ///
    /// When a segment's first document cannot be read.
    pub fn bases(&self, searcher: &tantivy::Searcher) -> std::io::Result<Vec<u64>> {
        self.view.bases(searcher)
    }

    /// The fields of the shard's schema that searches read.
    #[must_use]
    pub fn schema_fields(&self) -> crate::store::SchemaFields {
        self.view.schema_fields()
    }

    /// The mappings that the last request brought.
    #[must_use]
    pub fn mappings(&self) -> Arc<Mappings> {
        Arc::clone(&self.current_mappings())
    }

    pub(super) fn current_mappings(&self) -> MutexGuard<'_, Arc<Mappings>> {
        self.mappings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
