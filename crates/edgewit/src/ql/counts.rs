//! How many statements this node got, for `_plugins/_sql/stats` and `_plugins/_ppl/stats` (ADR 0402).

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use axum::{http::StatusCode, response::Response};

use crate::nodes_stats::system::now_millis;

/// How long the counts called `…_count` are gathered before they show, as OpenSearch's
/// `plugins.query.metrics.rolling_interval` by default.
const INTERVAL_MILLIS: u64 = 60_000;

/// The statements of one language.
#[derive(Debug, Default)]
pub struct Counts {
    total: AtomicU64,
    lately: Lately,
    /// Those refused with a 4xx, and those that failed with a 5xx.
    refused: Lately,
    failed: Lately,
}

/// The count of the last whole interval, and that of the one that runs.
#[derive(Debug, Default)]
struct Lately(Mutex<Intervals>);

#[derive(Debug, Default, Clone, Copy)]
struct Intervals {
    number: u64,
    count: u64,
    before: u64,
}

impl Intervals {
    /// The intervals once the one with `number` runs.
    fn at(self, number: u64) -> Self {
        if number == self.number {
            return self;
        }
        let before = if number == self.number + 1 {
            self.count
        } else {
            0
        };
        Self {
            number,
            count: 0,
            before,
        }
    }
}

impl Lately {
    const fn new() -> Self {
        Self(Mutex::new(Intervals {
            number: 0,
            count: 0,
            before: 0,
        }))
    }

    fn add(&self, now: u64) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut intervals = kept.at(now / INTERVAL_MILLIS);
        intervals.count += 1;
        *kept = intervals;
    }

    /// The count of the last whole interval.
    fn shown(&self, now: u64) -> u64 {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.at(now / INTERVAL_MILLIS).before
    }
}

/// Those of SQL and of PPL, since the node started.
pub static SQL: Counts = Counts::new();
pub static PPL: Counts = Counts::new();

/// The requests about data sources (ADR 0513).
pub static CREATED: Counts = Counts::new();
pub static REPLACED: Counts = Counts::new();
pub static PATCHED: Counts = Counts::new();
pub static READ: Counts = Counts::new();
pub static DELETED: Counts = Counts::new();

/// The counts of all requests about data sources, by the end of their names.
#[must_use]
pub fn of_sources() -> Vec<(String, u64)> {
    let requests = [
        ("create", &CREATED),
        ("put", &REPLACED),
        ("patch", &PATCHED),
        ("get", &READ),
        ("delete", &DELETED),
    ];
    let now = now_millis();
    let mut shown: Vec<(String, u64)> = requests
        .iter()
        .map(|(name, counts)| (format!("{name}_request_count"), counts.lately.shown(now)))
        .collect();
    let refused = requests.iter().map(|(_, counts)| counts.refused.shown(now));
    shown.push(("failed_request_count_cuserr".to_owned(), refused.sum()));
    let failed = requests.iter().map(|(_, counts)| counts.failed.shown(now));
    shown.push(("failed_request_count_syserr".to_owned(), failed.sum()));
    shown
}

impl Counts {
    const fn new() -> Self {
        Self {
            total: AtomicU64::new(0),
            lately: Lately::new(),
            refused: Lately::new(),
            failed: Lately::new(),
        }
    }

    /// Counts a statement and how it was `answered`, which it gives back.
    pub fn count(&self, answered: Result<Response, Response>) -> Result<Response, Response> {
        let status = match &answered {
            Ok(answer) | Err(answer) => answer.status(),
        };
        self.add(status, now_millis());
        answered
    }

    fn add(&self, status: StatusCode, now: u64) {
        self.total.fetch_add(1, Ordering::Relaxed);
        self.lately.add(now);
        if status.is_client_error() {
            self.refused.add(now);
        } else if status.is_server_error() {
            self.failed.add(now);
        }
    }

    /// Each count by the end of its name.
    #[must_use]
    pub fn shown(&self) -> [(&'static str, u64); 4] {
        self.at(now_millis())
    }

    fn at(&self, now: u64) -> [(&'static str, u64); 4] {
        [
            ("request_total", self.total.load(Ordering::Relaxed)),
            ("request_count", self.lately.shown(now)),
            ("failed_request_count_cuserr", self.refused.shown(now)),
            ("failed_request_count_syserr", self.failed.shown(now)),
        ]
    }
}

#[cfg(test)]
mod tests;
