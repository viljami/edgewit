//! Bringing primaries back from their repositories (ADR 0142): one this node has no files of, and one whose term starts
//! from the repositories in place of the files here.

use std::{
    fs,
    time::{Instant, SystemTime},
};

use super::Engine;
use crate::{
    atomic_file::{self, create_dir_all},
    catalog::IndexMeta,
    error::IndexError,
    shard::{WAL_DIR, remote::Backup},
};

/// The file that names the primary term in which a shard was last brought back.
pub(in crate::engine) const RESTORED: &str = "restored";

impl Engine {
    /// Writes the shard's files here from its repositories when this node, its primary's, has none, because its last
    /// node is gone, or when the primary's term starts from the repositories. The caller holds the index's gate.
    pub(in crate::engine) fn bring_back(
        &self,
        backup: &Backup,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<(), IndexError> {
        if !self.is_local(&meta.uuid, number) {
            return Ok(());
        }
        let term = self.terms.leads(&meta.uuid, number);
        let term = term.ok_or_else(|| IndexError::shard_unavailable(&meta.name, number))?;
        let restores = self.terms.restores(&meta.uuid, number);
        let replace = restores.is_some_and(|term| self.restored(meta, number) != Some(term));
        self.download(backup, (meta, number), (term, replace))
    }

    /// Replaces the files of every shard of the closed index `meta` by what the repositories hold, on a single node.
    ///
    /// # Errors
    ///
    /// The index is not remote-backed, or a repository cannot be read; the shards not replaced yet stay as they are.
    pub fn restore(&self, meta: &IndexMeta) -> Result<(), IndexError> {
        let _gate = self.gates.of(&meta.uuid);
        for number in 0..meta.settings.number_of_shards {
            let backup = self.backup(meta, number)?.ok_or_else(|| {
                IndexError::illegal_argument(format!("[{}] has no repository", meta.name))
            })?;
            self.download(&backup, (meta, number), (1, true))?;
        }
        Ok(())
    }

    fn download(
        &self,
        backup: &Backup,
        (meta, number): (&IndexMeta, u32),
        (term, replace): (u64, bool),
    ) -> Result<(), IndexError> {
        let started = Instant::now();
        let dir = self.shard_dir(meta, number);
        let brought = backup.download(&dir, self.writer_memory, (term, replace))?;
        if brought.is_none() && !replace {
            return Ok(());
        }
        create_dir_all(&dir)?;
        atomic_file::write(&dir, RESTORED, term.to_string().as_bytes())?;
        tracing::info!(
            "brought [{}][{number}] back from its repositories in {} ms: {} files",
            meta.name,
            started.elapsed().as_millis(),
            brought.map_or(0, |brought| brought.files)
        );
        Ok(())
    }

    /// The primary term in which shard `number` of `meta` was last brought back here.
    fn restored(&self, meta: &IndexMeta, number: u32) -> Option<u64> {
        let marker = self.shard_dir(meta, number).join(RESTORED);
        let term = atomic_file::read_to_string(&marker).ok()?;
        term.parse().ok()
    }

    /// When shard `number` of `meta` was last brought back here.
    #[must_use]
    pub fn restored_at(&self, meta: &IndexMeta, number: u32) -> Option<SystemTime> {
        let marker = fs::metadata(self.shard_dir(meta, number).join(RESTORED));
        marker.ok()?.modified().ok()
    }

    /// Closes the copies this node holds whose primary, about to be here, starts from the repositories: they are of
    /// another primary. Called before [`Engine::set_local_shards`], so no request takes such a copy for the primary.
    pub fn close_replaced(&self) {
        let open: Vec<(String, u32)> = self.read_shards().keys().cloned().collect();
        for (uuid, number) in open {
            let Some(term) = self.terms.restores(&uuid, number) else {
                continue;
            };
            let _gate = self.gates.of(&uuid);
            let held = self
                .catalog
                .list()
                .into_iter()
                .find(|meta| meta.uuid == uuid);
            if held.is_some_and(|meta| self.restored(&meta, number) != Some(term)) {
                self.close_copy(&uuid, number);
            }
        }
    }

    /// Opens the primaries this node is to bring back from their repositories: without files here, or with those of
    /// another primary. A request that needs one first opens it itself.
    pub fn bring_all_back(&self) {
        for meta in self.catalog.list() {
            if meta.closed || meta.settings.remote_store.is_none() {
                continue;
            }
            for number in 0..meta.settings.number_of_shards {
                let is_open = || {
                    self.read_shards()
                        .contains_key(&(meta.uuid.clone(), number))
                };
                if !self.is_local(&meta.uuid, number) || is_open() {
                    continue;
                }
                let restores = self.terms.restores(&meta.uuid, number);
                let has_files = self.shard_dir(&meta, number).join(WAL_DIR).exists();
                if (!has_files
                    || restores.is_some_and(|term| self.restored(&meta, number) != Some(term)))
                    && let Err(err) = self.open_shard(&meta, number)
                {
                    tracing::warn!(
                        "cannot bring [{}][{number}] back: {}",
                        meta.name,
                        err.reason
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
