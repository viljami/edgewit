//! The engine's scheduled rollup runs (ADR 0013), apart from the document paths.

use super::{Engine, peers::change};
use crate::{
    id,
    rollup::{
        jobs::{Entry, Status},
        run::{Outcome, run},
    },
};

impl Engine {
    /// Runs every rollup job due at `now_ms` and records each outcome for `_explain` (ADR 0013). A job that is not
    /// continuous is disabled once it has run, as OpenSearch does; a failed job is disabled until `_start`.
    pub fn run_rollups(&self, now_ms: i64) {
        if !self.is_recovered() {
            return;
        }
        for mut entry in self.rollups.due(now_ms).unwrap_or_default() {
            let job = &mut entry.job;
            let own = entry.meta.metadata_id.or(job.metadata_id.take());
            job.metadata_id = own.or_else(|| id::generate().ok());
            let from = job.continuous.then_some(entry.meta.next_window_start);
            let mut outcome = Outcome::default();
            let result = run(self, job, from.flatten(), now_ms, &mut outcome);
            if let Err(reason) = &result {
                tracing::warn!("rollup job [{}] failed: {reason}", job.id);
            }
            let recorded = change(self.peers().as_deref(), &mut || {
                self.rollups
                    .finish_run(&job.id, now_ms, |entry| {
                        entry.meta.metadata_id.clone_from(&job.metadata_id);
                        record(entry, outcome, &result);
                    })
                    .map_err(|err| err.reason)
            });
            if let Err(reason) = recorded {
                tracing::error!("recording rollup job [{}] failed: {reason}", job.id);
            }
        }
    }
}

/// Records in `entry` what its run came to.
fn record(entry: &mut Entry, outcome: Outcome, result: &Result<(), String>) {
    let meta = &mut entry.meta;
    meta.stats.add(outcome.stats);
    meta.next_window_start = outcome.next_window_start;
    meta.failure_reason = result.clone().err();
    meta.status = Some(match result {
        Err(_) => Status::Failed,
        // A continuous job waits for the first document of its source.
        Ok(()) if entry.job.continuous && meta.next_window_start.is_none() => Status::Init,
        Ok(()) if entry.job.continuous => Status::Started,
        Ok(()) => Status::Finished,
    });
    if matches!(meta.status, Some(Status::Finished | Status::Failed)) {
        entry.job.enabled = false;
        entry.job.enabled_time = None;
    }
}
