//! What runs on every shard copy a node holds: `_refresh`, `_flush`, `_forcemerge` and `_cache/clear`.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::Engine;
use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    scripts::Shelf,
    settings::Level,
    shard::{Shard, WAL_DIR},
};

/// How many shards open at once.
const OPENERS: usize = 8;

/// What an operation did on the copies this node holds of the indices an expression names.
#[derive(Debug, Default)]
pub struct Ran {
    /// The open indices, also those this node holds no copy of.
    pub indices: Vec<IndexMeta>,
    /// How many copies it ran on.
    pub done: u64,
    pub failed: Vec<FailedCopy>,
}

/// A shard copy of this node that an operation failed on.
#[derive(Debug)]
pub struct FailedCopy {
    pub index: String,
    pub shard: u32,
    pub error: IndexError,
}

impl Engine {
    /// Resolves `expr` like [`crate::catalog::Catalog::resolve`] and refreshes every copy this node holds of every
    /// shard of every result, primaries and replicas (spec §3 D6).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::open_indices`]. A copy that fails is in [`Ran::failed`].
    pub fn refresh(&self, expr: &str) -> Result<Ran, IndexError> {
        self.on_copies(expr, Shard::refresh_asked)
    }

    /// Merges the segments of every such copy down to at most `max_segments`.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::open_indices`], and `cluster_block_exception` for a block on metadata. A copy that fails is in [`Ran::failed`].
    pub fn force_merge(&self, expr: &str, max_segments: usize) -> Result<Ran, IndexError> {
        self.catalog.resolve_for(expr, Level::MetadataWrite)?;
        self.on_copies(expr, |shard| shard.force_merge(max_segments).map(|_| ()))
    }

    /// Runs `run` on every copy this node holds of the indices `expr` names. A copy that fails stops no other; one
    /// that is deleted or moved away meanwhile is left out.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::open_indices`].
    pub fn on_copies(
        &self,
        expr: &str,
        run: impl Fn(&Shard) -> io::Result<()>,
    ) -> Result<Ran, IndexError> {
        let held = |uuid: &str, shard| self.holds(uuid, shard);
        let mut ran = Ran {
            indices: self.open_indices(expr)?,
            ..Ran::default()
        };
        self.open_together(&ran.indices, held);
        for meta in &ran.indices {
            for shard in (0..meta.settings.number_of_shards).filter(|n| held(&meta.uuid, *n)) {
                let result = self.open_copy(meta, shard).and_then(|copy| Ok(run(&copy)?));
                match result {
                    Ok(()) => ran.done += 1,
                    Err(_) if self.is_deleted(meta) || !held(&meta.uuid, shard) => {}
                    Err(error) => ran.failed.push(FailedCopy {
                        index: meta.name.clone(),
                        shard,
                        error,
                    }),
                }
            }
        }
        ran.indices.retain(|meta| !self.is_deleted(meta));
        Ok(ran)
    }

    /// Whether this node holds a copy of shard `number` of index `uuid`.
    pub(super) fn holds(&self, uuid: &str, number: u32) -> bool {
        self.is_local(uuid, number) || self.is_replica(uuid, number)
    }

    /// As [`Engine::targets`], with the replicas on this node too.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`].
    pub fn held(&self, expr: &str) -> Result<Vec<crate::search::Target>, IndexError> {
        self.targets_where(expr, |uuid, number| self.holds(uuid, number))
    }

    /// Every copy this node holds of an open index, primaries and replicas, opened.
    ///
    /// # Errors
    ///
    /// A copy cannot be opened.
    pub fn local_copies(&self) -> Result<Vec<(IndexMeta, Arc<Shard>)>, IndexError> {
        let mut indices = self.catalog.list();
        indices.retain(|meta| !meta.closed);
        self.open_together(&indices, |uuid, number| self.holds(uuid, number));
        let mut copies = Vec::new();
        for mut meta in indices {
            meta.scripts = Shelf(Some(Arc::clone(&self.scripts)));
            for number in 0..meta.settings.number_of_shards {
                if self.holds(&meta.uuid, number) {
                    match self.open_copy(&meta, number) {
                        Ok(shard) => copies.push((meta.clone(), shard)),
                        // Deleted or closed since the catalog was listed: no copy of it is here any more.
                        Err(error)
                            if matches!(
                                error.kind,
                                ErrorKind::IndexNotFoundException | ErrorKind::IndexClosedException
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(copies)
    }

    /// Opens the shards of `indices` that `keep` names, are not open yet and have files, several at once. After a start
    /// a request on many indices finds most of them so, and on a slow disk opening one is mostly waiting. A shard that
    /// cannot be opened fails when it is used.
    pub fn open_together(&self, indices: &[IndexMeta], keep: impl Fn(&str, u32) -> bool) {
        let shut: Vec<(&IndexMeta, u32)> = {
            let open = self.read_shards();
            indices
                .iter()
                .filter(|meta| !meta.closed)
                .flat_map(|meta| (0..meta.settings.number_of_shards).map(move |n| (meta, n)))
                .filter(|(meta, n)| keep(&meta.uuid, *n))
                .filter(|(meta, n)| !open.contains_key(&(meta.uuid.clone(), *n)))
                .collect()
        };
        if shut.len() < 2 {
            return;
        }
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..shut.len().min(OPENERS) {
                scope.spawn(|| {
                    while let Some((meta, n)) = shut.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if self.shard_dir(meta, *n).join(WAL_DIR).exists() {
                            let _ = self.open_copy(meta, *n);
                        }
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests;
