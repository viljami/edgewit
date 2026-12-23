//! Remote-backed indices on a node (ADR 0142): where each shard uploads to, and which shards to upload.

use std::sync::Arc;

use super::Engine;
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    remote::{Segments, log::Log},
    shard::{
        Shard,
        remote::{Backup, stats::BackupStats},
    },
};

pub(super) mod back;
pub(crate) mod deleted;

impl Engine {
    /// Where shard `number` of `meta` uploads to; `None` when its index is not remote-backed.
    pub(super) fn backup(
        &self,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<Option<Backup>, IndexError> {
        let Some(remote) = &meta.settings.remote_store else {
            return Ok(None);
        };
        let (_, segments) = self.repositories.get(&remote.segments)?;
        let (_, log) = self.repositories.get(&remote.translog)?;
        Ok(Some(Backup::new(
            Segments::new(segments, &meta.uuid, number),
            Log::new(log, &meta.uuid, number),
        )))
    }

    /// What the uploads and downloads of shard `number` of `meta` did, when this node holds its primary; `None` when the
    /// index is not remote-backed.
    ///
    /// # Errors
    ///
    /// The shard is not here, or cannot be opened.
    pub fn backup_stats(
        &self,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<Option<BackupStats>, IndexError> {
        if meta.settings.remote_store.is_none() {
            return Ok(None);
        }
        Ok(self.open_shard(meta, number)?.backup_stats()?)
    }

    /// The open shards of remote-backed indices, to [`Shard::back_up`].
    #[must_use]
    pub fn backed_up(&self) -> Vec<Arc<Shard>> {
        let shards = self.read_shards();
        let backed_up = shards.values().filter(|shard| shard.has_backup());
        backed_up.cloned().collect()
    }
}

#[cfg(test)]
mod tests;
