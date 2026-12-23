//! What runs on every shard copy a node holds: `_refresh`, `_flush`, `_forcemerge` and `_cache/clear`.

use std::io;

use super::Engine;
use crate::{catalog::IndexMeta, error::IndexError, shard::Shard};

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
    /// Those of [`Engine::open_indices`]. A copy that fails is in [`Ran::failed`].
    pub fn force_merge(&self, expr: &str, max_segments: usize) -> Result<Ran, IndexError> {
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
        let held = |uuid: &str, shard| self.is_local(uuid, shard) || self.is_replica(uuid, shard);
        let mut ran = Ran {
            indices: self.open_indices(expr)?,
            ..Ran::default()
        };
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
}

#[cfg(test)]
mod tests;
