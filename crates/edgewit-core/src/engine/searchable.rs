//! Indices searched from a snapshot on a node (ADR 0143): making their segments and opening shards over them.

use std::{
    fs, io,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use super::Engine;
use crate::{
    error::{ErrorKind, IndexError},
    mapping::Mappings,
    searchable::{self, cache::CacheStats, directory::Remote},
    settings::searchable::Searchable,
    shard::Shard,
    store::Store,
};

/// Tells apart the directories of segments made at once.
static BUILDS: AtomicU64 = AtomicU64::new(0);

impl Engine {
    /// Shard `number` of an index searched from the snapshot `of`: its segments stay in the repository, and `dir` holds
    /// only its empty WAL.
    pub(super) fn open_searchable(
        &self,
        of: &Searchable,
        number: u32,
        dir: &Path,
        mappings: &Mappings,
    ) -> Result<Shard, IndexError> {
        let (_, store) = self.repositories.get(&of.repository)?;
        let segments = of.segments(store, number);
        let commit = segments.latest()?.ok_or_else(|| {
            io::Error::other(format!(
                "repository [{}] has no segments of shard [{number}] of [{}] in snapshot [{}]",
                of.repository, of.index, of.snapshot
            ))
        })?;
        let remote = Remote::new(segments, commit, self.repositories.cache.get()?);
        let size = remote.size();
        let opened = Store::over(Box::new(remote), self.writer_memory)?;
        Ok(Shard::over(dir, opened, mappings)?.with_elsewhere(size))
    }

    /// Makes the segments of the `shards` shards of the snapshot index `of`, those the repository lacks. A failed one
    /// leaves the others, so trying again goes on where this ended.
    ///
    /// # Errors
    ///
    /// The repository cannot be read or written, or this node's disk not written.
    pub fn build_searchable(
        &self,
        of: &Searchable,
        shards: u32,
        mappings: &Mappings,
    ) -> Result<(), IndexError> {
        let (_, store) = self.repositories.get(&of.repository)?;
        for number in 0..shards {
            let unique = BUILDS.fetch_add(1, Ordering::Relaxed);
            let dir = self.repositories.cache.builds().join(unique.to_string());
            let built =
                searchable::build::build(&store, of, number, mappings, (&dir, self.writer_memory));
            if let Err(err) = built {
                // What was made of it may be nothing yet, and why it failed says more than why it cannot be removed.
                let _ = fs::remove_dir_all(&dir);
                return Err(err.into());
            }
        }
        Ok(())
    }

    /// Whether index `uuid` is searched from a snapshot.
    #[must_use]
    pub fn is_searchable(&self, uuid: &str) -> bool {
        let metas = self.catalog.list();
        let meta = metas.iter().find(|meta| meta.uuid == uuid);
        meta.is_some_and(|meta| meta.settings.searchable.is_some())
    }

    /// Refuses to delete the snapshots `names` (comma-separated) of `repository` while an index is searched from one.
    ///
    /// # Errors
    ///
    /// OpenSearch's `snapshot_in_use_deletion_exception`.
    pub fn check_unused(&self, repository: &str, names: &str) -> Result<(), IndexError> {
        let used = self.catalog.list().into_iter().any(|meta| {
            meta.settings.searchable.is_some_and(|of| {
                of.repository == repository && names.split(',').any(|name| name == of.snapshot)
            })
        });
        if !used {
            return Ok(());
        }
        let names: Vec<&str> = names.split(',').collect();
        Err(IndexError::of(
            ErrorKind::SnapshotInUseDeletionException,
            format!(
                "[{repository}:[{}]] These remote snapshots are backing some indices and hence can't be deleted! No \
                 snapshots were deleted.",
                names.join(", ")
            ),
        ))
    }

    /// What this node's cache of snapshots holds and did.
    #[must_use]
    pub fn cache_stats(&self) -> CacheStats {
        self.repositories.cache.stats()
    }

    /// Empties this node's cache of snapshots. Returns how many bytes it held.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when a file cannot be removed.
    pub fn prune_cache(&self) -> Result<u64, IndexError> {
        Ok(self.repositories.cache.get()?.prune()?)
    }
}

#[cfg(test)]
mod tests;
