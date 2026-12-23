//! The actions that change the managed index in one step (ADR 0152): `close`, `open`, `read_only`, `read_write`,
//! `replica_count` and `index_priority`, with the index-management plugin's step names and messages. Each does what
//! the index API of its name does, so a block or the shard limit refuses it as it refuses a request.

use serde_json::json;

use super::{
    ActionKind,
    managed::{Managed, Step},
    run::{count_failure, message},
};
use crate::{engine::Engine, error::IndexError, settings::Update};

const BLOCKS_WRITE: &str = "index.blocks.write";
const PRIORITY: &str = "index.priority";
const REPLICAS: &str = "index.number_of_replicas";

/// One attempt at an action: its step, and what it says when it worked and when it did not.
struct Attempt {
    step: &'static str,
    done: String,
    failed: String,
    result: Result<(), IndexError>,
}

/// Attempts `kind` on the index `name`; `None` for an action of more than one step or with an outcome of its own.
fn attempt(engine: &Engine, name: &str, kind: &ActionKind) -> Option<Attempt> {
    Some(match kind {
        ActionKind::Close => Attempt {
            step: "attempt_close",
            done: "Successfully closed index".to_owned(),
            failed: "Failed to close index".to_owned(),
            result: engine.close(name).map(|_| ()),
        },
        ActionKind::Open => Attempt {
            step: "attempt_open",
            done: "Successfully opened index".to_owned(),
            failed: "Failed to open index".to_owned(),
            result: engine.open(name),
        },
        ActionKind::ReadOnly => Attempt {
            step: "set_read_only",
            done: READ_ONLY.0.to_owned(),
            failed: READ_ONLY.1.to_owned(),
            result: block_writes(engine, name, true),
        },
        ActionKind::ReadWrite => Attempt {
            step: "set_read_write",
            done: "Successfully set index to read-write".to_owned(),
            failed: "Failed to set index to read-write".to_owned(),
            result: block_writes(engine, name, false),
        },
        ActionKind::ReplicaCount(replicas) => Attempt {
            step: "attempt_set_replica_count",
            done: format!("Successfully set number_of_replicas to {replicas}"),
            failed: format!("Failed to set number_of_replicas to {replicas}"),
            result: set(engine, name, REPLICAS, &json!(replicas)),
        },
        ActionKind::IndexPriority(priority) => Attempt {
            step: "attempt_set_index_priority",
            done: format!("Successfully set index priority to {priority}"),
            failed: format!("Failed to set index priority to {priority}"),
            result: set(engine, name, PRIORITY, &json!(priority)),
        },
        ActionKind::Rollover(_)
        | ActionKind::Delete
        | ActionKind::Snapshot(_)
        | ActionKind::ForceMerge(_) => return None,
    })
}

/// Runs the action `kind` on the index `name` at `now_ms`; a failure is tried again on the next runs, up to
/// `retries` times.
pub(super) fn run(
    engine: &Engine,
    name: &str,
    managed: &mut Managed,
    kind: &ActionKind,
    retries: u64,
    now_ms: i64,
) {
    let Some(attempt) = attempt(engine, name, kind) else {
        return;
    };
    let (status, text) = match &attempt.result {
        Ok(()) => ("completed", attempt.done),
        Err(_) => ("failed", attempt.failed),
    };
    managed.info = message(&format!("{text} [index={name}]"));
    managed.step = Some(Step {
        name: attempt.step.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    if let Err(err) = attempt.result {
        managed.info.insert("cause".to_owned(), err.reason.into());
        count_failure(managed, retries);
    }
}

/// What an attempt to stop the writes to an index says when it worked and when it did not.
pub(super) const READ_ONLY: (&str, &str) = (
    "Successfully set index to read-only",
    "Failed to set index to read-only",
);

/// Sets the index's `write` block: despite its name, the plugin's `read_only` action sets no `read_only` block, which
/// would refuse the actions after it.
pub(super) fn block_writes(engine: &Engine, name: &str, on: bool) -> Result<(), IndexError> {
    set(engine, name, BLOCKS_WRITE, &json!(on))
}

/// What `PUT /{name}/_settings` with the one setting `key` does.
fn set(
    engine: &Engine,
    name: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<(), IndexError> {
    let update = Update::from_body(json!({ key: value }).to_string().as_bytes())?;
    engine.check_blocking(update.blocks())?;
    engine
        .catalog()
        .update_resolved(name, update.level(), |meta| meta.update_settings(&update))
        .map(|_| ())
}
