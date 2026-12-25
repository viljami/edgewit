//! A shard's operation counters for `_stats` (T-154): indexing and search totals since the shard was opened, as
//! OpenSearch counts them since its node started.

pub mod groups;

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use groups::Groups;

use super::{Outcome, Written};
use crate::error::IndexError;

#[derive(Debug, Default)]
pub struct Counters {
    index_total: AtomicU64,
    index_time_ms: AtomicU64,
    index_failed: AtomicU64,
    delete_total: AtomicU64,
    noop_update_total: AtomicU64,
    query_total: AtomicU64,
    query_time_ms: AtomicU64,
    refresh_total: AtomicU64,
    pub groups: Groups,
}

/// A copy of the counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub index_total: u64,
    pub index_time_ms: u64,
    pub index_failed: u64,
    pub delete_total: u64,
    pub noop_update_total: u64,
    pub query_total: u64,
    pub query_time_ms: u64,
    pub refresh_total: u64,
}

fn millis(took: Duration) -> u64 {
    u64::try_from(took.as_millis()).unwrap_or(u64::MAX)
}

impl Counters {
    /// Counts a batch of writes that took `took`.
    pub fn writes(&self, results: &[Result<Written, IndexError>], took: Duration) {
        for result in results {
            let counter = match result {
                Ok(written) => match written.outcome {
                    Outcome::Created | Outcome::Updated => &self.index_total,
                    Outcome::Deleted => &self.delete_total,
                    Outcome::Noop => &self.noop_update_total,
                    Outcome::NotFound => continue,
                },
                Err(_) => &self.index_failed,
            };
            counter.fetch_add(1, Ordering::Relaxed);
        }
        self.index_time_ms
            .fetch_add(millis(took), Ordering::Relaxed);
    }

    /// Counts one search of the shard that took `took`, in the `groups` that it names too.
    pub fn query(&self, took: Duration, groups: &[String]) {
        self.groups.count(groups, millis(took));
        self.query_total.fetch_add(1, Ordering::Relaxed);
        self.query_time_ms
            .fetch_add(millis(took), Ordering::Relaxed);
    }

    pub fn refresh(&self) {
        self.refresh_total.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let get = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Snapshot {
            index_total: get(&self.index_total),
            index_time_ms: get(&self.index_time_ms),
            index_failed: get(&self.index_failed),
            delete_total: get(&self.delete_total),
            noop_update_total: get(&self.noop_update_total),
            query_total: get(&self.query_total),
            query_time_ms: get(&self.query_time_ms),
            refresh_total: get(&self.refresh_total),
        }
    }
}
