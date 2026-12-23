//! The engine's scheduled rollup runs (ADR 0013), apart from the document paths.

use super::{Engine, peers::change};
use crate::rollup::{
    jobs::{Entry, Status},
    run::{self, Outcome},
};

impl Engine {
    /// Runs every rollup job due at `now_ms` and records each outcome for `_explain` (ADR 0013). A job that is not
    /// continuous is disabled once it has run, as OpenSearch does; a failed job is disabled until `_start`.
    pub fn run_rollups(&self, now_ms: i64) {
        if !self.is_recovered() {
            return;
        }
        for entry in self.rollups.due(now_ms).unwrap_or_default() {
            let job = &entry.job;
            let from = job
                .continuous
                .then_some(entry.meta.next_window_start)
                .flatten();
            let result = run::run(self, job, from, now_ms);
            if let Err(reason) = &result {
                tracing::warn!("rollup job [{}] failed: {reason}", job.id);
            }
            let recorded = change(self.peers().as_deref(), &mut || {
                self.rollups
                    .finish_run(&job.id, now_ms, |entry| record(entry, &result))
                    .map_err(|err| err.reason)
            });
            if let Err(reason) = recorded {
                tracing::error!("recording rollup job [{}] failed: {reason}", job.id);
            }
        }
    }
}

/// Records in `entry` what its run came to.
fn record(entry: &mut Entry, result: &Result<Outcome, String>) {
    let meta = &mut entry.meta;
    if meta.metadata_id.is_none() {
        meta.metadata_id = crate::id::generate().ok();
    }
    match result {
        Ok(outcome) => {
            meta.stats.add(outcome.stats);
            meta.next_window_start = outcome.next_window_start;
            meta.failure_reason = None;
            meta.status = Some(if entry.job.continuous {
                Status::Started
            } else {
                Status::Finished
            });
        }
        Err(reason) => {
            meta.failure_reason = Some(reason.clone());
            meta.status = Some(Status::Failed);
        }
    }
    if meta.status != Some(Status::Started) {
        entry.job.enabled = false;
        entry.job.enabled_time = None;
    }
}
