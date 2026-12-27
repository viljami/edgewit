//! The actions that change the managed index in one step (ADR 0152): `close`, `open`, `read_only`, `read_write`,
//! `replica_count` and `index_priority`, with the index-management plugin's step names and messages. Each does what
//! the index API of its name does, so a block or the shard limit refuses it as it refuses a request.

use serde_json::json;

use super::{
    ActionKind, aliases,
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
            done: format!("Successfully closed index [index={name}]"),
            failed: format!("Failed to close index [index={name}]"),
            result: engine.close(name).map(|_| ()),
        },
        ActionKind::Open => Attempt {
            step: "attempt_open",
            done: format!("Successfully opened index [index={name}]"),
            failed: format!("Failed to open index [index={name}]"),
            result: engine.open(name),
        },
        ActionKind::ReadOnly => Attempt {
            step: "set_read_only",
            done: format!("{} [index={name}]", READ_ONLY.0),
            failed: format!("{} [index={name}]", READ_ONLY.1),
            result: block_writes(engine, name, true),
        },
        ActionKind::ReadWrite => Attempt {
            step: "set_read_write",
            done: format!("Successfully set index to read-write [index={name}]"),
            failed: format!("Failed to set index to read-write [index={name}]"),
            result: block_writes(engine, name, false),
        },
        ActionKind::ReplicaCount(replicas) => Attempt {
            step: "attempt_set_replica_count",
            done: format!("Successfully set number_of_replicas to {replicas} [index={name}]"),
            failed: format!("Failed to set number_of_replicas to {replicas} [index={name}]"),
            result: set(engine, name, &json!({REPLICAS: replicas})),
        },
        ActionKind::IndexPriority(priority) => Attempt {
            step: "attempt_set_index_priority",
            done: format!("Successfully set index priority to {priority} [index={name}]"),
            failed: format!("Failed to set index priority to {priority} [index={name}]"),
            result: set(engine, name, &json!({PRIORITY: priority})),
        },
        ActionKind::Alias(changes) => Attempt {
            step: "attempt_alias",
            done: format!("Successfully updated alias [index={name}]"),
            failed: aliases::failed(name, changes),
            result: aliases::change(engine, name, changes),
        },
        ActionKind::Allocation(allocation) => Attempt {
            step: "attempt_allocation",
            done: format!("Successfully updated allocation setting [index={name}]"),
            failed: format!("Failed to update allocation setting [index={name}]"),
            result: set(engine, name, &aliases::placement(allocation)),
        },
        ActionKind::Rollover(_)
        | ActionKind::Delete
        | ActionKind::Snapshot(_)
        | ActionKind::ForceMerge(_)
        | ActionKind::Notification(_)
        | ActionKind::Rollup(_)
        | ActionKind::Transform(_)
        | ActionKind::Shrink(_) => return None,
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
    managed.info = message(&text);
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
    set(engine, name, &json!({BLOCKS_WRITE: on}))
}

/// What `PUT /{name}/_settings` with `settings` does.
fn set(engine: &Engine, name: &str, settings: &serde_json::Value) -> Result<(), IndexError> {
    let update = Update::from_body(settings.to_string().as_bytes())?;
    engine.check_blocking(update.blocks())?;
    engine
        .catalog()
        .update_resolved(name, update.level(), |meta| meta.update_settings(&update))
        .map(|_| ())
}
