//! The force merge action (ADR 0152): stops the writes to the index, starts the merge of its shards, and waits on
//! later runs until the merge has ended, with the index-management plugin's step names and messages.

use serde_json::{Map, Value};

use super::{
    actions::{READ_ONLY, block_writes},
    managed::{Managed, Step},
    run::{count_failure, message},
};
use crate::{catalog::IndexMeta, engine::Engine};

/// The step that stops the writes.
pub(super) const READ_ONLY_STEP: &str = "attempt_set_read_only";

/// The step that starts the merge.
pub(super) const CALL: &str = "attempt_call_force_merge";

/// The step that waits for it to end.
const WAIT: &str = "wait_for_force_merge";

/// How a merge that was asked for is going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merge {
    Running,
    Done,
    /// Why it failed.
    Failed(String),
}

/// Merges that go on between the runs of ISM.
pub trait Merges {
    /// Merges every shard of the index `name` down to at most `max_segments` segments, in the background. While the
    /// merge goes on, a second call only says so; the first call after its end says how it ended.
    fn merge(&self, name: &str, max_segments: u32) -> Merge;
}

/// Runs the next step of the action `(max_num_segments, retry.count)` for the index of `meta` at `now_ms`. A failed
/// step is tried again on the next runs, up to `retry.count` times.
pub(super) fn run(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    (max_segments, retries): (u32, u64),
    now_ms: i64,
    merges: &dyn Merges,
) {
    let index = &meta.name;
    let next = managed.step.as_ref().map_or(READ_ONLY_STEP, next);
    let (status, text, cause) = match next {
        READ_ONLY_STEP => match block_writes(engine, index, true) {
            Ok(()) => ("completed", READ_ONLY.0, None),
            Err(err) => ("failed", READ_ONLY.1, Some(err.reason)),
        },
        CALL => {
            managed.max_num_segments = Some(max_segments);
            match merges.merge(index, max_segments) {
                Merge::Running => ("completed", "Successfully called force merge", None),
                Merge::Done => ("completed", "Successfully completed force merge", None),
                Merge::Failed(cause) => ("failed", "Failed to start force merge", Some(cause)),
            }
        }
        _ => match merges.merge(index, max_segments) {
            Merge::Running => (
                "condition_not_met",
                "Waiting for force merge to complete",
                None,
            ),
            Merge::Done => (
                "completed",
                "Successfully confirmed segments force merged",
                None,
            ),
            Merge::Failed(cause) => ("failed", "Failed to force merge", Some(cause)),
        },
    };
    managed.step = Some(Step {
        name: next.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    managed.info = info(text, index, cause);
    if status == "failed" {
        count_failure(managed, retries);
    }
}

/// The step after `step`: the same again until it has completed.
fn next(step: &Step) -> &'static str {
    match (step.name.as_str(), step.status.as_str()) {
        (READ_ONLY_STEP, "completed") | (CALL, "failed") => CALL,
        (CALL | WAIT, _) => WAIT,
        _ => READ_ONLY_STEP,
    }
}

fn info(text: &str, index: &str, cause: Option<String>) -> Map<String, Value> {
    let mut info = message(&format!("{text} [index={index}]"));
    if let Some(cause) = cause {
        info.insert("cause".to_owned(), cause.into());
    }
    info
}
