//! A shard's copies in a cluster (ADR 0022). The primary sends the WAL records of every write to its replicas, which
//! append and apply them with the primary's `_seq_no` and version, so every copy holds the same documents in the
//! same order. A new or returning copy gets every document from the primary while writes to the shard wait.

use std::{io, sync::Arc};

use crate::{
    error::IndexError,
    store::StoredDoc,
    wal::{Op, Record},
};

use super::Shard;

/// Sends a primary's writes to the shard's replicas. Implemented by the cluster; a single node has none.
pub trait Replicator: Send + Sync + std::fmt::Debug {
    /// Sends `records`, just written to shard `shard` of index `uuid`, to every in-sync replica. Returns, once each
    /// has them or a replica that failed is no longer counted in sync, how many replicas applied them.
    ///
    /// # Errors
    ///
    /// The records could not reach a replica and the replica could not be taken out of sync: the write is not
    /// acknowledged.
    fn replicate(&self, uuid: &str, shard: u32, records: &[Record]) -> Result<u64, IndexError>;

    /// How many copies of shard `shard` of index `uuid` are active: the primary and its in-sync replicas on live
    /// nodes (`wait_for_active_shards`).
    fn active_copies(&self, uuid: &str, shard: u32) -> u64;

    /// Refreshes the replicas of shard `shard` of index `uuid`, after a forced refresh of its primary on this node,
    /// so a search on any copy sees the write. A replica that misses it refreshes on its own schedule.
    fn refresh(&self, uuid: &str, shard: u32);
}

/// Where a shard's writes are replicated.
#[derive(Debug, Clone)]
pub struct Replication {
    pub uuid: String,
    pub to: Arc<dyn Replicator>,
}

impl Shard {
    /// This shard, sending its writes through `replication`.
    #[must_use]
    pub fn with_replication(self, replication: Option<Replication>) -> Self {
        Self {
            replication,
            ..self
        }
    }

    /// How many copies of this shard are active: the primary alone on a single node.
    #[must_use]
    pub fn active_copies(&self) -> u64 {
        self.replication.as_ref().map_or(1, |replication| {
            replication.to.active_copies(&replication.uuid, self.number)
        })
    }

    /// Refreshes this shard and, on a primary in a cluster, its replicas (`?refresh` on a write).
    ///
    /// # Errors
    ///
    /// This copy's refresh fails.
    pub fn refresh_copies(&self) -> io::Result<()> {
        self.refresh()?;
        if let Some(replication) = &self.replication {
            replication.to.refresh(&replication.uuid, self.number);
        }
        Ok(())
    }

    /// Runs `f` while no write reaches this shard: writes and their replication wait, so a copy taken inside sees
    /// every acknowledged write and misses none that follows.
    pub fn exclusive<T>(&self, f: impl FnOnce() -> T) -> T {
        let _order = self
            .order
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f()
    }

    /// Appends and applies records the primary wrote, skipping those this copy already has. Returns the next
    /// `_seq_no`.
    ///
    /// # Errors
    ///
    /// The WAL or tantivy fails.
    pub fn apply_replicated(&self, records: &[Record]) -> io::Result<u64> {
        let mut inner = self.lock();
        let new: Vec<Record> = records
            .iter()
            .filter(|record| record.seq_no >= inner.next_seq_no)
            .cloned()
            .collect();
        if !new.is_empty() {
            inner.wal.append(&new)?;
        }
        for record in &new {
            inner.next_seq_no = inner.next_seq_no.max(record.seq_no + 1);
            inner.apply(record)?;
        }
        Ok(inner.next_seq_no)
    }

    /// Every document as a WAL record with its `_seq_no` and version, oldest first, and the next `_seq_no`. Commits
    /// first, so the copy covers every acknowledged write. Call it inside [`Shard::exclusive`].
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn snapshot(&self) -> io::Result<(Vec<Record>, u64)> {
        let mut inner = self.lock();
        inner.commit()?;
        let mut records: Vec<Record> = inner
            .store
            .all_docs()?
            .into_iter()
            .map(
                |(
                    id,
                    StoredDoc {
                        source,
                        version,
                        seq_no,
                    },
                )| Record {
                    seq_no,
                    op: Op::Index,
                    id,
                    version,
                    source: Some(source),
                },
            )
            .collect();
        records.sort_by_key(|record| record.seq_no);
        Ok((records, inner.next_seq_no))
    }

    /// Fills this empty shard with a primary's [`Shard::snapshot`] and commits it.
    ///
    /// # Errors
    ///
    /// The WAL or tantivy fails.
    pub fn restore(&self, records: &[Record], next_seq_no: u64) -> io::Result<()> {
        let mut inner = self.lock();
        if !records.is_empty() {
            inner.wal.append(records)?;
        }
        for record in records {
            inner.apply(record)?;
        }
        inner.next_seq_no = next_seq_no;
        inner.store.commit_anyway(next_seq_no)?;
        inner.live.clear();
        inner.wal.truncate()
    }
}
