//! Segment replication on a node (ADR 0100): a primary's commit as files, and a replica that takes them.

use crate::{error::IndexError, store::CommitPoint};

use super::Engine;

impl Engine {
    /// The last commit of this node's primary of shard `number` of index `uuid`, as its files.
    ///
    /// # Errors
    ///
    /// The primary is not on this node, or the commit cannot be read.
    pub fn commit_point(&self, uuid: &str, number: u32) -> Result<CommitPoint, IndexError> {
        let (meta, shard) = self.copy_of(uuid, number)?;
        self.check_local(&meta, number)?;
        Ok(shard.commit_point()?)
    }

    /// `len` bytes from `offset` of segment file `name` of the last commit of this node's primary of shard `number`
    /// of index `uuid`.
    ///
    /// # Errors
    ///
    /// The primary is not on this node, or its last commit has no such file.
    pub fn read_segment_file(
        &self,
        (uuid, number): (&str, u32),
        name: &str,
        offset: u64,
        len: u64,
    ) -> Result<Vec<u8>, IndexError> {
        let (meta, shard) = self.copy_of(uuid, number)?;
        self.check_local(&meta, number)?;
        Ok(shard.read_segment_file(name, offset, len)?)
    }

    /// The files of `point`, a commit of the primary of `term`, that this node's replica of shard `number` of index `uuid` lacks;
    /// `None` when the replica does not follow its primary, already holds as much, or must be repaired first.
    ///
    /// # Errors
    ///
    /// No such copy here.
    pub fn missing_files(
        &self,
        uuid: &str,
        number: u32,
        (point, term): (&CommitPoint, u64),
    ) -> Result<Option<Vec<String>>, IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.missing_files(point, term))
    }

    /// Writes segment file `name` into this node's replica of shard `number` of index `uuid`: `next` gives its bytes,
    /// a part at a time, then `None`.
    ///
    /// # Errors
    ///
    /// No such copy here, `next` fails, or the file cannot be written.
    pub fn copy_segment_file(
        &self,
        (uuid, number): (&str, u32),
        name: &str,
        next: impl FnMut() -> std::io::Result<Option<Vec<u8>>>,
    ) -> Result<(), IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.copy_segment_file(name, next)?)
    }

    /// Makes the primary's commit `point`, whose files were all copied, the commit of this node's replica of shard
    /// `number` of index `uuid`.
    ///
    /// # Errors
    ///
    /// No such copy here, or the commit cannot be installed.
    pub fn install(
        &self,
        uuid: &str,
        number: u32,
        (point, term): (&CommitPoint, u64),
    ) -> Result<(), IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.install(point, term)?)
    }

    /// Whether this node's copy of shard `number` of index `uuid` is a replica that takes its primary's segments.
    #[must_use]
    pub fn follows(&self, uuid: &str, number: u32) -> bool {
        self.copy_of(uuid, number)
            .is_ok_and(|(_, shard)| shard.follows())
    }

    /// The replicas of this node that take their primary's segments, by index uuid and shard number.
    #[must_use]
    pub fn followers(&self) -> Vec<(String, u32)> {
        let shards = self.read_shards();
        let followers = shards.iter().filter(|(_, shard)| shard.follows());
        followers.map(|(key, _)| key.clone()).collect()
    }

    /// Makes each open copy of an index with segment replication follow its primary when it is a replica here, and
    /// index on its own when it is the primary.
    pub(super) fn follow_primaries(&self) {
        let metas = self.catalog.list();
        for ((uuid, number), shard) in self.read_shards().iter() {
            let Some(meta) = metas.iter().find(|meta| meta.uuid == *uuid) else {
                continue;
            };
            if !meta.settings.segment_replication {
                continue;
            }
            let follows = !self.is_local(uuid, *number) && self.is_replica(uuid, *number);
            if let Err(err) = shard.follow(follows) {
                tracing::error!(
                    "[{}][{number}] cannot index the writes it held as a replica: {err}",
                    meta.name
                );
            }
        }
    }
}
