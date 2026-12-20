//! Runs snapshot management policies (ADR 0072): each step moves a policy's creation and deletion workflows through
//! their state machines, as the index-management plugin's job does every minute. Snapshots are taken and deleted
//! through [`Snapshots`], the node's own snapshot API.

use serde_json::{Map, Value, json};

use super::{
    Deletion, Policy,
    schedule::Schedule,
    snapshot_name,
    store::{Entry, Execution, Metadata, Workflow},
};
use crate::{catalog::glob_matches, units};

/// The attempts a failed step gets, as in OpenSearch.
const RETRIES: u32 = 3;

/// How long a failed start waits before its next attempt: the plugin's job interval.
const RETRY_DELAY_MS: i64 = 60_000;

/// A snapshot as a repository lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    /// `IN_PROGRESS`, `SUCCESS`, `PARTIAL` or `FAILED`.
    pub state: String,
    pub start_ms: i64,
    /// The `sm_policy` of its user metadata.
    pub policy: Option<String>,
}

/// The snapshot API a policy uses.
pub trait Snapshots {
    /// Starts the snapshot `name` in `repository` with the request body `body`, without waiting for it.
    ///
    /// # Errors
    ///
    /// Why it could not be started.
    fn create(&self, repository: &str, name: &str, body: &Value) -> Result<(), String>;

    /// Every snapshot of `repository`.
    ///
    /// # Errors
    ///
    /// Why they could not be listed.
    fn list(&self, repository: &str) -> Result<Vec<Listed>, String>;

    /// Deletes the snapshots `names` of `repository`.
    ///
    /// # Errors
    ///
    /// Why they could not be deleted.
    fn delete(&self, repository: &str, names: &[String]) -> Result<(), String>;
}

/// The policy's metadata after one step at `now`; `random` makes a new snapshot's name unique.
#[must_use]
pub fn step(entry: &Entry, now: i64, snapshots: &dyn Snapshots, random: &str) -> Metadata {
    let mut meta = entry.meta.clone();
    if !entry.policy.enabled {
        return meta;
    }
    if let (Some(creation), Some(workflow)) = (&entry.policy.creation, meta.creation.as_mut()) {
        let schedule = Schedule::parse(&creation.schedule).ok();
        let limit = creation.time_limit.as_deref();
        create(
            &entry.policy,
            workflow,
            schedule.as_ref(),
            limit,
            now,
            snapshots,
            random,
        );
    }
    if let (Some(deletion), Some(workflow)) = (&entry.policy.deletion, meta.deletion.as_mut()) {
        let schedule = Schedule::parse(&deletion.schedule).ok();
        delete(
            &entry.policy,
            deletion,
            workflow,
            schedule.as_ref(),
            now,
            snapshots,
        );
    }
    meta
}

/// The creation workflow: when its trigger time comes, it starts a snapshot, then waits for it to end.
fn create(
    policy: &Policy,
    workflow: &mut Workflow,
    schedule: Option<&Schedule>,
    time_limit: Option<&str>,
    now: i64,
    snapshots: &dyn Snapshots,
    random: &str,
) {
    if workflow.current_state == "CREATING" {
        let Some(name) = workflow
            .started
            .as_ref()
            .and_then(|started| started.first())
            .cloned()
        else {
            reset(workflow, "CREATION_START");
            return;
        };
        let state = match snapshots.list(policy.repository()) {
            Ok(listed) => listed
                .into_iter()
                .find(|snapshot| snapshot.name == name)
                .map(|snapshot| snapshot.state),
            Err(cause) => {
                return fail(
                    workflow,
                    ("CREATING", "CREATION_START"),
                    now,
                    None,
                    "Failed to read the snapshot.",
                    &cause,
                );
            }
        };
        match state.as_deref() {
            Some("SUCCESS") => {
                finish(
                    workflow,
                    "CREATION_START",
                    now,
                    "SUCCESS",
                    format!("Snapshot {name} creation has finished successfully."),
                );
            }
            Some("IN_PROGRESS") if !exceeded(time_limit, workflow, now) => {}
            Some("IN_PROGRESS") => {
                let limit = time_limit.unwrap_or_default();
                finish(
                    workflow,
                    "CREATION_START",
                    now,
                    "TIME_LIMIT_EXCEEDED",
                    format!("Time limit {limit} exceeded during snapshot creation step"),
                );
            }
            Some(other) => {
                finish(
                    workflow,
                    "CREATION_START",
                    now,
                    "FAILED",
                    format!("Snapshot {name} creation ended in state {other}."),
                );
            }
            None => {
                finish(
                    workflow,
                    "CREATION_START",
                    now,
                    "FAILED",
                    format!("Snapshot {name} is missing."),
                );
            }
        }
        return;
    }
    if !due(workflow, schedule, now) {
        return;
    }
    let name = snapshot_name(policy, now, random);
    match snapshots.create(policy.repository(), &name, &snapshot_body(policy)) {
        Ok(()) => {
            "CREATING".clone_into(&mut workflow.current_state);
            workflow.started = Some(vec![name.clone()]);
            workflow.retry = None;
            workflow.latest_execution = Some(Execution {
                status: "IN_PROGRESS".to_owned(),
                start_time: now,
                end_time: None,
                message: Some(format!(
                    "Snapshot {name} creation has been started and waiting for completion."
                )),
                cause: None,
            });
        }
        Err(cause) => {
            let next = schedule.and_then(|schedule| schedule.next_after(now));
            let message = "Caught exception while creating snapshot.";
            fail(
                workflow,
                ("CREATION_START", "CREATION_START"),
                now,
                next,
                message,
                &cause,
            );
        }
    }
}

/// The deletion workflow: when its trigger time comes, it deletes the policy's snapshots its condition no longer
/// keeps.
fn delete(
    policy: &Policy,
    deletion: &Deletion,
    workflow: &mut Workflow,
    schedule: Option<&Schedule>,
    now: i64,
    snapshots: &dyn Snapshots,
) {
    if !due(workflow, schedule, now) {
        return;
    }
    let listed = match snapshots.list(policy.repository()) {
        Ok(listed) => listed,
        Err(cause) => {
            let next = schedule.and_then(|schedule| schedule.next_after(now));
            let message =
                "Caught exception while getting snapshots to decide which snapshots to delete.";
            return fail(
                workflow,
                ("DELETION_START", "DELETION_START"),
                now,
                next,
                message,
                &cause,
            );
        }
    };
    let doomed = to_delete(policy, deletion, listed, now);
    if doomed.is_empty() {
        workflow.retry = None;
        return;
    }
    match snapshots.delete(policy.repository(), &doomed) {
        Ok(()) => finish(
            workflow,
            "DELETION_START",
            now,
            "SUCCESS",
            format!("Snapshots {doomed:?} deletion has finished."),
        ),
        Err(cause) => {
            let next = schedule.and_then(|schedule| schedule.next_after(now));
            let message = "Caught exception while deleting snapshot.";
            fail(
                workflow,
                ("DELETION_START", "DELETION_START"),
                now,
                next,
                message,
                &cause,
            );
        }
    }
}

/// The finished snapshots of the policy (or of its `snapshot_pattern`) that its deletion condition no longer keeps:
/// beyond `max_count` or older than `max_age`, but never the newest `min_count`.
#[must_use]
pub fn to_delete(
    policy: &Policy,
    deletion: &Deletion,
    listed: Vec<Listed>,
    now: i64,
) -> Vec<String> {
    let mut finished: Vec<Listed> = listed
        .into_iter()
        .filter(|snapshot| snapshot.state != "IN_PROGRESS")
        .filter(|snapshot| {
            snapshot.policy.as_deref() == Some(policy.name.as_str())
                || deletion
                    .snapshot_pattern
                    .as_deref()
                    .is_some_and(|patterns| {
                        patterns
                            .split(',')
                            .any(|pattern| glob_matches(pattern.trim(), &snapshot.name))
                    })
        })
        .collect();
    // Oldest first.
    finished.sort_by_key(|snapshot| snapshot.start_ms);
    let min = usize::try_from(deletion.min_count).unwrap_or(usize::MAX);
    let deletable = finished.len().saturating_sub(min);
    let over_count = deletion
        .max_count
        .and_then(|max| usize::try_from(max).ok())
        .map_or(0, |max| finished.len().saturating_sub(max));
    let max_age = deletion
        .max_age
        .as_deref()
        .and_then(units::time_ms)
        .and_then(|age| i64::try_from(age).ok());
    finished
        .iter()
        .enumerate()
        .take(deletable)
        .filter(|(at, snapshot)| {
            *at < over_count || max_age.is_some_and(|age| snapshot.start_ms < now - age)
        })
        .map(|(_, snapshot)| snapshot.name.clone())
        .collect()
}

/// The snapshot request a policy sends: its `snapshot_config` without the naming fields, tagged with the policy.
fn snapshot_body(policy: &Policy) -> Value {
    let mut body: Map<String, Value> = policy
        .snapshot_config
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "repository" | "date_format" | "date_format_timezone" | "timezone"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut metadata = body
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    metadata.insert("sm_policy".to_owned(), json!(policy.name));
    body.insert("metadata".to_owned(), Value::Object(metadata));
    Value::Object(body)
}

/// Whether the workflow's trigger time has come; if so, the next one is set.
fn due(workflow: &mut Workflow, schedule: Option<&Schedule>, now: i64) -> bool {
    let Some(schedule) = schedule else {
        return false;
    };
    match workflow.trigger_time {
        Some(time) if now >= time => {
            workflow.trigger_time = schedule.next_after(now);
            true
        }
        Some(_) => false,
        None => {
            workflow.trigger_time = schedule.next_after(now);
            false
        }
    }
}

fn exceeded(limit: Option<&str>, workflow: &Workflow, now: i64) -> bool {
    let started = workflow
        .latest_execution
        .as_ref()
        .map_or(now, |execution| execution.start_time);
    limit
        .and_then(units::time_ms)
        .and_then(|limit| i64::try_from(limit).ok())
        .is_some_and(|limit| now - started > limit)
}

/// Ends the current run with `status` and goes back to `start`.
fn finish(workflow: &mut Workflow, start: &str, now: i64, status: &str, message: String) {
    let start_time = workflow
        .latest_execution
        .as_ref()
        .map_or(now, |execution| execution.start_time);
    workflow.latest_execution = Some(Execution {
        status: status.to_owned(),
        start_time,
        end_time: Some(now),
        message: Some(message),
        cause: None,
    });
    reset(workflow, start);
}

fn reset(workflow: &mut Workflow, start: &str) {
    start.clone_into(&mut workflow.current_state);
    workflow.started = None;
    workflow.retry = None;
}

/// A failed step: retried from `stay` while attempts are left (a start a minute later), then given up as `FAILED`
/// back at `start`, due again at `next` when given.
fn fail(
    workflow: &mut Workflow,
    (stay, start): (&str, &str),
    now: i64,
    next: Option<i64>,
    message: &str,
    cause: &str,
) {
    let left = workflow
        .retry
        .map_or(RETRIES, |count| count.saturating_sub(1));
    let start_time = workflow
        .latest_execution
        .as_ref()
        .map_or(now, |execution| execution.start_time);
    if left == 0 {
        workflow.latest_execution = Some(Execution {
            status: "FAILED".to_owned(),
            start_time,
            end_time: Some(now),
            message: Some(message.to_owned()),
            cause: Some(cause.to_owned()),
        });
        reset(workflow, start);
        if next.is_some() {
            workflow.trigger_time = next;
        }
        return;
    }
    if stay.ends_with("_START") {
        workflow.trigger_time = Some(now + RETRY_DELAY_MS);
    }
    stay.clone_into(&mut workflow.current_state);
    workflow.retry = Some(left);
    workflow.latest_execution = Some(Execution {
        status: "RETRYING".to_owned(),
        start_time,
        end_time: None,
        message: Some(message.to_owned()),
        cause: Some(cause.to_owned()),
    });
}

#[cfg(test)]
mod tests;
