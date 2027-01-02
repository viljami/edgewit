//! The searches that run on after somebody stopped them (ADR 0520): `_nodes/stats/task_cancellation` counts those that took
//! longer than `task_cancellation.duration_millis` to end.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};

use serde_json::{Value, json};

use super::{Entry, Tasks, Work, now};

pub(crate) const ENABLED: &str = "task_cancellation.enabled";
pub(crate) const DURATION: &str = "task_cancellation.duration_millis";
const DEFAULT_MILLIS: i64 = 10_000;

/// Whether this node adds them up, and after how many milliseconds a stopped search is one of them.
static IS_COUNTED: AtomicBool = AtomicBool::new(true);
static MILLIS: AtomicI64 = AtomicI64::new(DEFAULT_MILLIS);

/// Sets both; without `millis` it is OpenSearch's default.
pub(crate) fn set(is_counted: bool, millis: Option<i64>) {
    IS_COUNTED.store(is_counted, Relaxed);
    MILLIS.store(millis.unwrap_or(DEFAULT_MILLIS), Relaxed);
}

/// How many have ended since the node started: whole searches, and parts of searches.
#[derive(Debug, Default)]
pub(super) struct Lingered {
    whole: AtomicU64,
    parts: AtomicU64,
}

/// Whether `entry` is a search that was stopped long ago at `time`, and if so, whether it is a part of one.
fn is_late(entry: &Entry, time: u64) -> Option<bool> {
    let Work::Search(search) = &entry.work else {
        return None;
    };
    let since = i64::try_from(time.saturating_sub(entry.cancelled?)).unwrap_or(i64::MAX);
    // OpenSearch compares whole seconds.
    (since / 1000 >= MILLIS.load(Relaxed) / 1000).then(|| search.is_part())
}

impl Lingered {
    /// Counts `entry`, which ends now, if it is one of them.
    pub(super) fn note(&self, entry: &Entry) {
        if !IS_COUNTED.load(Relaxed) {
            return;
        }
        match is_late(entry, now()) {
            Some(true) => self.parts.fetch_add(1, Relaxed),
            Some(false) => self.whole.fetch_add(1, Relaxed),
            None => 0,
        };
    }
}

impl Tasks {
    /// `task_cancellation` of `_nodes/stats`.
    pub(crate) fn stopped(&self) -> Value {
        let time = now();
        let late: Vec<bool> = {
            let entries = self.entries();
            let running = entries.values().filter(|entry| entry.finished.is_none());
            running.filter_map(|entry| is_late(entry, time)).collect()
        };
        let side = |is_part: bool, ended: &AtomicU64| {
            let running = late.iter().filter(|late| **late == is_part).count() as u64;
            let counted = if IS_COUNTED.load(Relaxed) { running } else { 0 };
            json!({
                "current_count_post_cancel": running,
                "total_count_post_cancel": ended.load(Relaxed) + counted,
            })
        };
        json!({
            "search_task": side(false, &self.lingered.whole),
            "search_shard_task": side(true, &self.lingered.parts),
        })
    }
}

#[cfg(test)]
mod tests;
