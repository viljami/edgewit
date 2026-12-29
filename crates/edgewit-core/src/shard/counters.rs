//! What a shard has done since it was opened, for `_stats` (T-154, ADR 0465), as OpenSearch counts since its node
//! started.

pub mod groups;
pub mod timed;

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use groups::Groups;
use timed::{Timed, Times};

use super::{Outcome, Written};
use crate::{
    error::{ErrorKind, IndexError},
    store::work::{Merges, Work},
    wal::depth::{Depth, Held},
};

#[derive(Debug, Default)]
pub struct Counters {
    pub indexed: Timed,
    index_failed: AtomicU64,
    deleted: Timed,
    noop_updates: AtomicU64,
    /// When it last indexed a document, in milliseconds since the epoch.
    last_indexed: AtomicU64,
    found: Timed,
    missing: Timed,
    queries: Timed,
    queries_failed: AtomicU64,
    fetches: Timed,
    pub scrolls: Timed,
    pub pits: Timed,
    pub suggests: Timed,
    pub refreshes: Timed,
    /// The store's commits and merges.
    work: Arc<Work>,
    /// What the WAL holds.
    wal: Arc<Depth>,
    pub groups: Groups,
}

/// A copy of the counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub indexed: Times,
    pub index_failed: u64,
    pub deleted: Times,
    pub noop_updates: u64,
    pub last_indexed: u64,
    pub found: Times,
    pub missing: Times,
    pub queries: Times,
    pub queries_failed: u64,
    pub fetches: Times,
    pub scrolls: Times,
    pub pits: Times,
    pub suggests: Times,
    pub refreshes: Times,
    pub commits: Times,
    pub merges: Merges,
    pub wal: Held,
}

/// Whether the shard itself fails so. A document that cannot be read never reaches OpenSearch's.
fn is_of_shard(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::VersionConflictEngineException | ErrorKind::IoException
    )
}

/// Its part of `took` for `count` of `all`.
fn part(took: Duration, count: u64, all: u64) -> Duration {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    let all = u32::try_from(all).unwrap_or(u32::MAX).max(1);
    took / all * count
}

impl Counters {
    /// The counters of a shard whose store does `work` and whose log is `wal`.
    #[must_use]
    pub fn of(work: &Arc<Work>, wal: &Arc<Depth>) -> Self {
        Self {
            work: Arc::clone(work),
            wal: Arc::clone(wal),
            ..Self::default()
        }
    }

    /// Counts a batch of writes that took `took`.
    pub fn writes(&self, results: &[Result<Written, IndexError>], took: Duration) {
        let (mut indexed, mut deleted) = (0, 0);
        for result in results {
            match result.as_ref().map(|written| written.outcome) {
                Ok(Outcome::Created | Outcome::Updated) => indexed += 1,
                Ok(Outcome::Deleted | Outcome::NotFound) => deleted += 1,
                Ok(Outcome::Noop) => {
                    self.noop_updates.fetch_add(1, Ordering::Relaxed);
                }
                Err(refused) if !is_of_shard(refused.kind) => {}
                Err(_) => {
                    self.index_failed.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        let all = indexed + deleted;
        self.indexed.add(indexed, part(took, indexed, all));
        self.deleted.add(deleted, part(took, deleted, all));
        if indexed > 0 {
            let now = u64::try_from(crate::search::now()).unwrap_or(0);
            self.last_indexed.fetch_max(now, Ordering::Relaxed);
        }
    }

    /// Counts a document that was asked for, which `is_there` or not.
    pub fn got(&self, is_there: bool, took: Duration) {
        let of = if is_there { &self.found } else { &self.missing };
        of.add(1, took);
    }

    /// Runs `search`, one search of the shard, and counts it, in the `groups` that it names too, or as one that failed.
    ///
    /// # Errors
    ///
    /// Those of `search`.
    pub fn query<T, E>(
        &self,
        groups: &[String],
        search: impl FnOnce() -> Result<T, E>,
    ) -> Result<(T, Duration), E> {
        let running = self.queries.begin();
        let found = search();
        match found {
            Ok(found) => {
                let took = running.end();
                self.groups.count(groups, took);
                Ok((found, took))
            }
            Err(failed) => {
                running.forget();
                self.queries_failed.fetch_add(1, Ordering::Relaxed);
                Err(failed)
            }
        }
    }

    /// Runs `search`, which reads no document to show it, such as a count, and counts it as OpenSearch does: as a query
    /// and as a fetch of nothing.
    ///
    /// # Errors
    ///
    /// Those of `search`.
    pub fn pass<T, E>(&self, search: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let (found, _) = self.query(&[], search)?;
        self.fetch(&[], 0, 0, Duration::ZERO);
        Ok(found)
    }

    /// Counts the reading of `hits` of its documents, whose search named `groups` and read `all` in `took`.
    pub fn fetch(&self, groups: &[String], hits: usize, all: usize, took: Duration) {
        let took = part(took, hits as u64, all as u64);
        self.fetches.add(1, took);
        self.groups.fetched(groups, took);
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let get = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Snapshot {
            indexed: self.indexed.times(),
            index_failed: get(&self.index_failed),
            deleted: self.deleted.times(),
            noop_updates: get(&self.noop_updates),
            last_indexed: get(&self.last_indexed),
            found: self.found.times(),
            missing: self.missing.times(),
            queries: self.queries.times(),
            queries_failed: get(&self.queries_failed),
            fetches: self.fetches.times(),
            scrolls: self.scrolls.times(),
            pits: self.pits.times(),
            suggests: self.suggests.times(),
            refreshes: self.refreshes.times(),
            commits: self.work.commits.times(),
            merges: self.work.merges(),
            wal: self.wal.held(),
        }
    }
}

#[cfg(test)]
mod tests;
