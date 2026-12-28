//! The snapshot action (ADR 0073): starts a snapshot of the index, then waits on later runs until the repository
//! lists it as finished, with the index-management plugin's step names and messages.

use serde_json::{Map, Value, json};

use super::{
    Snapshot,
    managed::{Managed, Step},
    rules,
    run::{count_failure, message},
};
use crate::{
    catalog::IndexMeta,
    ingest::{document::Document, mustache::Template},
    sm::run::Snapshots,
};

/// The step that starts the snapshot.
pub(super) const ATTEMPT: &str = "attempt_snapshot";

/// The step that waits for it to finish.
const WAIT: &str = "wait_for_snapshot";

/// The user metadata the plugin gives the snapshots it takes.
const CREATED_BY: &str = "Open Distro for Elasticsearch Index Management";

/// Runs the action's next step for the index of `meta` at `now_ms`. A failed step is retried on the next runs, up
/// to `retries` times.
pub(super) fn run(
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Snapshot,
    retries: u64,
    now_ms: i64,
    snapshots: &dyn Snapshots,
) {
    let waiting = managed.step.as_ref().is_some_and(|step| {
        step.name == WAIT || (step.name == ATTEMPT && step.status == "completed")
    });
    let (name, status, info) = if waiting {
        wait(
            &meta.name,
            managed.snapshot_name.as_deref(),
            action,
            snapshots,
        )
    } else {
        let (status, info, started) = attempt(meta, action, now_ms, snapshots);
        if started.is_some() {
            managed.snapshot_name = started;
        }
        (ATTEMPT, status, info)
    };
    managed.step = Some(Step {
        name: name.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    managed.info = info;
    if status == "failed" {
        count_failure(managed, retries);
    }
}

/// Starts the snapshot: its status, its info, and its name when it started.
fn attempt(
    meta: &IndexMeta,
    action: &Snapshot,
    now_ms: i64,
    snapshots: &dyn Snapshots,
) -> (&'static str, Map<String, Value>, Option<String>) {
    let index = &meta.name;
    let rules = rules::get();
    if rules.denies(&action.repository) {
        let why = format!(
            "Snapshot repository [{}] is blocked in [{}] [index={index}]",
            action.repository,
            rules.repositories.join(", ")
        );
        return ("failed", message(&why), None);
    }
    let failed = |cause: String| {
        let mut info = message(&format!("Failed to create snapshot [index={index}]"));
        info.insert("cause".to_owned(), json!(cause));
        ("failed", info, None)
    };
    let name = match snapshot_name(meta, &action.snapshot, now_ms) {
        Ok(name) => name,
        Err(cause) => return failed(cause),
    };
    let body = json!({
        "indices": index,
        "include_global_state": false,
        "metadata": {"snapshot_created": CREATED_BY},
    });
    match snapshots.create(&action.repository, &name, &body) {
        Ok(()) => (
            "completed",
            message(&format!("Successfully started snapshot [index={index}]")),
            Some(name),
        ),
        Err(cause) => failed(cause),
    }
}

/// Checks the started snapshot: its step, status and info.
fn wait(
    index: &str,
    name: Option<&str>,
    action: &Snapshot,
    snapshots: &dyn Snapshots,
) -> (&'static str, &'static str, Map<String, Value>) {
    let Some(name) = name else {
        return (
            WAIT,
            "failed",
            message(&format!(
                "Unable to retrieve [snapshot_name] from ActionProperties=null [index={index}]"
            )),
        );
    };
    let listed = match snapshots.list(&action.repository) {
        Ok(listed) => listed,
        Err(cause) => {
            let mut info = message(&format!("Failed to get status of snapshot [index={index}]"));
            info.insert("cause".to_owned(), json!(cause));
            return (WAIT, "failed", info);
        }
    };
    let Some(found) = listed.into_iter().find(|listed| listed.name == name) else {
        return (
            WAIT,
            "failed",
            message(&format!("Snapshot doesn't exist [index={index}]")),
        );
    };
    let (status, text) = match found.state.as_str() {
        "IN_PROGRESS" => ("condition_not_met", "Snapshot currently in progress"),
        "SUCCESS" => ("completed", "Successfully created snapshot"),
        _ => ("failed", "Snapshot doesn't exist"),
    };
    let mut info = message(&format!("{text} [index={index}]"));
    info.insert("state".to_owned(), json!(found.state));
    (WAIT, status, info)
}

/// The snapshot's name: the template rendered with `ctx.index` and `ctx.indexUuid`, the index's name when it renders
/// empty (an empty template stays empty), then `-` and the UTC time.
fn snapshot_name(meta: &IndexMeta, template: &str, now_ms: i64) -> Result<String, String> {
    let rendered = if template.trim().is_empty() {
        template.to_owned()
    } else {
        let parsed = Template::parse(template).map_err(|err| err.reason)?;
        let mut model = Map::new();
        model.insert(
            "ctx".to_owned(),
            json!({"index": meta.name, "indexUuid": meta.uuid}),
        );
        let rendered = parsed.render(&Document::new(model, &[], String::new()));
        if rendered.trim().is_empty() {
            meta.name.clone()
        } else {
            rendered
        }
    };
    let at = jiff::Timestamp::from_millisecond(now_ms).map_err(|err| err.to_string())?;
    Ok(format!(
        "{rendered}-{}",
        at.strftime("%Y.%m.%d-%H:%M:%S%.3f")
    ))
}
