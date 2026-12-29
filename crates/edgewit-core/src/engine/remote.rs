//! Remote-backed indices on a node (ADR 0142): where each shard uploads to, and which shards to upload.

use std::sync::Arc;

use super::Engine;
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    remote::{Seen, Segments, log::Log},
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
        let places = self.remote_places(meta, number)?;
        Ok(places.map(|(segments, log)| Backup::new(segments, log)))
    }

    /// The commits and the log that shard `number` of `meta` has in its repositories; `None` when its index is not
    /// remote-backed.
    ///
    /// # Errors
    ///
    /// A repository is not registered or cannot be opened.
    pub fn remote_places(
        &self,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<Option<(Segments, Log)>, IndexError> {
        let Some(remote) = &meta.settings.remote_store else {
            return Ok(None);
        };
        let (_, segments) = self.repositories.get(&remote.segments)?;
        let (_, log) = self.repositories.get(&remote.translog)?;
        Ok(Some((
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

    /// The open shards of remote-backed indices, to [`Shard::back_up`], each after its index's uuid.
    #[must_use]
    pub fn backed_up(&self) -> Vec<(String, Arc<Shard>)> {
        let shards = self.read_shards();
        let backed_up = shards.iter().filter(|(_, shard)| shard.has_backup());
        backed_up
            .map(|((uuid, _), shard)| (uuid.clone(), Arc::clone(shard)))
            .collect()
    }

    /// Commits and uploads everything this node's primaries of index `uuid` hold ([`Shard::back_up_all`]).
    ///
    /// # Errors
    ///
    /// No such index, a shard cannot be opened, or an upload failed.
    pub fn back_up_all(&self, uuid: &str) -> Result<(), IndexError> {
        let meta = self.index_of(uuid)?;
        for number in 0..meta.settings.number_of_shards {
            if self.is_local(uuid, number) {
                self.open_shard(&meta, number)?.back_up_all()?;
            }
        }
        Ok(())
    }

    /// Makes the newest commit in the repository that of this node's copy of shard `number` of index `uuid`, which only
    /// searches. `seen` and the answer are those of [`Shard::mirror`].
    ///
    /// # Errors
    ///
    /// No such copy here, or its repository cannot be read.
    pub fn mirror(
        &self,
        (uuid, number): (&str, u32),
        seen: Option<Seen>,
    ) -> Result<Option<Seen>, IndexError> {
        let meta = self.index_of(uuid)?;
        let remote = meta.settings.remote_store.as_ref();
        let name = remote
            .map(|remote| remote.segments.as_str())
            .unwrap_or_default();
        let (_, store) = self.repositories.get(name)?;
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.mirror(&Segments::new(store, uuid, number), seen)?)
    }
}

#[cfg(test)]
mod tests;
