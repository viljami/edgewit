//! A shard's copies in a cluster (ADR 0022). The primary sends the WAL records of every write to its replicas, which
//! append and apply them with the primary's `_seq_no` and version, so every copy holds the same documents in the
//! same order. A new or returning copy gets every document from the primary while writes to the shard wait.

use std::{io, sync::Arc};

use crate::{
    error::IndexError,
    store::StoredDoc,
    wal::{Op, Record},
};

use super::{Inner, Shard};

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

    /// Tells the replicas of shard `shard` of index `uuid`, an index with segment replication, that its primary on
    /// this node committed, so they copy the new segments (ADR 0100). Returns at once; a replica that misses it
    /// copies them at the next commit.
    fn published(&self, uuid: &str, shard: u32);
}

/// Where a shard's writes are replicated.
#[derive(Debug, Clone)]
pub struct Replication {
    pub uuid: String,
    pub to: Arc<dyn Replicator>,
    /// Whether the replicas copy the primary's segments instead of indexing (ADR 0100).
    pub segments: bool,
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
        let _running = self.counters.refreshes.begin();
        self.lock().commit()?;
        if let Some(replication) = &self.replication {
            replication.to.refresh(&replication.uuid, self.number);
        }
        Ok(())
    }

    /// A refresh a caller asked for (`_refresh`): as [`Shard::refresh`], and a primary whose replicas copy its
    /// segments (ADR 0100) answers once they hold them, so a search on any copy then sees every write so far.
    ///
    /// # Errors
    ///
    /// This copy's refresh fails.
    pub fn refresh_asked(&self) -> io::Result<()> {
        if self.replication.as_ref().is_some_and(|r| r.segments) {
            self.refresh_copies()
        } else {
            self.refresh()
        }
    }

    /// Tells the replicas copying this primary's segments, when `before` is no longer its last commit (ADR 0100).
    pub(super) fn publish_since(&self, before: u64) {
        if let Some(replication) = self.replication.as_ref().filter(|r| r.segments)
            && self.lock().store.committed() != before
        {
            replication.to.published(&replication.uuid, self.number);
        }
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

    /// Ends this copy, whose files are about to be removed or replaced. A request that opened it before may still hold
    /// it: reads go on, a refresh has nothing to do, and a write or a copy of it is refused, so nothing is written
    /// into the files of the copy that takes its place.
    pub(crate) fn discard(&self) {
        let mut inner = self.lock();
        inner.discarded = true;
        inner.store.abandon();
    }

    /// This copy, to change it, unless it was discarded.
    pub(super) fn lock_kept(&self) -> io::Result<std::sync::MutexGuard<'_, Inner>> {
        let inner = self.lock();
        if inner.discarded {
            return Err(io::Error::other("this copy of the shard was replaced"));
        }
        Ok(inner)
    }

    /// Appends and applies records the primary of `term` wrote, skipping those this copy already has. Returns the
    /// next `_seq_no`. Records that would leave a gap are refused, so a copy always holds every operation below its
    /// next `_seq_no` and can be caught up from there (ADR 0052), and so are those of another primary term than this
    /// copy's documents: a new primary recovers its replicas first.
    ///
    /// # Errors
    ///
    /// The records start past this copy's next `_seq_no`, come from another primary term, or the WAL or tantivy
    /// fails.
    pub fn apply_replicated(&self, records: &[Record], term: u64) -> io::Result<u64> {
        let mut inner = self.lock_kept()?;
        if !inner.is_of(term) {
            return Err(io::Error::other(format!(
                "this copy holds the documents of primary term {}, not {term}: it must be recovered first",
                inner.history.term()
            )));
        }
        let (known, new): (Vec<&Record>, Vec<&Record>) = records
            .iter()
            .partition(|record| record.seq_no < inner.next_seq_no);
        for record in known {
            inner.history.arrived(record);
        }
        let new: Vec<Record> = new.into_iter().cloned().collect();
        if let Some(first) = new.first()
            && first.seq_no > inner.next_seq_no
        {
            return Err(io::Error::other(format!(
                "missed operations {} to {}",
                inner.next_seq_no,
                first.seq_no - 1
            )));
        }
        if !new.is_empty() {
            if inner.is_new() {
                inner.history.begin(term)?;
            }
            inner.wal.append(&new)?;
        }
        for record in &new {
            inner.next_seq_no = inner.next_seq_no.max(record.seq_no + 1);
            if inner.follows {
                inner.hold(record);
            } else {
                inner.apply(record)?;
            }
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
        let mut inner = self.lock_kept()?;
        inner.commit()?;
        let mut records: Vec<Record> = inner
            .store
            .all_docs()?
            .into_iter()
            .map(|(id, doc)| index_record(id, doc))
            .collect();
        records.sort_by_key(|record| record.seq_no);
        Ok((records, inner.next_seq_no))
    }
}

/// Document `id` as the WAL record that indexes it.
pub(super) fn index_record(id: String, doc: StoredDoc) -> Record {
    Record {
        seq_no: doc.seq_no,
        op: Op::Index,
        id,
        version: doc.version,
        source: Some(doc.source),
        routing: doc.routing,
    }
}

#[cfg(test)]
mod tests;
