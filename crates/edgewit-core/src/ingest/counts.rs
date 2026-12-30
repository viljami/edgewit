//! What the ingest pipelines of a node did, for `_nodes/stats`.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// How often something ended and failed, and for how long it ran.
#[derive(Debug, Default)]
pub struct Operation {
    ended: AtomicU64,
    failed: AtomicU64,
    nanos: AtomicU64,
}

impl Operation {
    /// As `_nodes/stats` shows it. A document's run is counted at its end, so that none is ever `current`.
    #[must_use]
    pub fn shown(&self) -> Value {
        json!({
            "count": self.ended.load(Relaxed),
            "time_in_millis": self.nanos.load(Relaxed) / 1_000_000,
            "current": 0,
            "failed": self.failed.load(Relaxed),
        })
    }
}

/// One run of something that is counted.
#[derive(Debug)]
pub struct Ended {
    operation: Arc<Operation>,
    took: Duration,
    failed: bool,
}

impl Ended {
    /// A run of `operation` that began at `since` and ends now.
    #[must_use]
    pub fn now(operation: &Arc<Operation>, since: Instant, failed: bool) -> Self {
        Self {
            operation: Arc::clone(operation),
            took: since.elapsed(),
            failed,
        }
    }

    /// Counts it.
    pub fn count(self) {
        let nanos = u64::try_from(self.took.as_nanos()).unwrap_or(u64::MAX);
        self.operation.ended.fetch_add(1, Relaxed);
        self.operation.nanos.fetch_add(nanos, Relaxed);
        let failed = u64::from(self.failed);
        self.operation.failed.fetch_add(failed, Relaxed);
    }
}

#[cfg(test)]
mod tests;
