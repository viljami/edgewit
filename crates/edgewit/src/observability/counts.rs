//! What `_local/stats` counts.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use serde_json::{Value, json};

/// How long one interval is, in milliseconds.
const INTERVAL: i64 = 60_000;

/// The names of the counts of errors.
const NAMES: [&str; 9] = [
    "opensearch_status",
    "opensearch_security",
    "version_conflict_engine",
    "index_not_found",
    "invalid_index_name",
    "illegal_argument",
    "illegal_state",
    "io",
    "internal_server_error",
];

/// What a node has answered since it began.
#[derive(Debug, Default)]
pub struct Counts(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    /// The answers that are no errors.
    all: u64,
    /// How often something happened in an interval.
    intervals: BTreeMap<(i64, &'static str), u64>,
}

impl Counts {
    fn add(&self, name: &'static str, now: i64) {
        let interval = now / INTERVAL;
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.all += u64::from(name == "success_count");
        kept.intervals.retain(|(at, _), _| *at >= interval - 1);
        *kept.intervals.entry((interval, name)).or_default() += 1;
    }

    /// Counts an answer at the time `now`.
    pub(super) fn answered(&self, now: i64) {
        self.add("success_count", now);
    }

    /// Counts an error under `name`, one of [`NAMES`].
    pub(super) fn failed(&self, name: &'static str, now: i64) {
        self.add(name, now);
    }

    /// Counts that somebody asked for an object of others.
    pub(super) fn denied(&self, now: i64) {
        self.add("permission_user_error", now);
    }

    /// The counts of the interval before `now`, and all answers so far.
    pub(super) fn shown(&self, now: i64) -> Value {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let before = now / INTERVAL - 1;
        let count = |name| kept.intervals.get(&(before, name)).copied().unwrap_or(0);
        let errors: BTreeMap<&str, u64> = NAMES.map(|name| (name, count(name))).into();
        // Only answers without an error count as requests, so none of the failed ones is ever seen here.
        json!({
            "request_total": kept.all, "request_count": count("success_count"),
            "success_count": count("success_count"), "failed_request_count_user_error": 0,
            "failed_request_count_system_error": 0, "exception": errors, "security_permission_error": 0,
            "permission_user_error": count("permission_user_error"),
        })
    }
}

#[cfg(test)]
mod tests;
