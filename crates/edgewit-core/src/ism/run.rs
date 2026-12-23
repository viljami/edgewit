//! Steps each managed index through its policy (ADR 0016), one step per run as OpenSearch's ISM runner does:
//! initialize the policy, run the state's next action, check the state's transitions, enter the next state.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{
    Action, ActionKind, Condition, Policy, Retry, Rollover, Transition, actions,
    force_merge::{self, Merges},
    managed::{ActionMeta, Managed, Phase, Step},
    snapshot,
};
use crate::{
    catalog::IndexMeta,
    engine::{Engine, peers},
    error::{ErrorKind, IndexError},
    rollover::{self, Request},
    sm::run::Snapshots,
    units,
};

/// What a step did to the index.
enum Outcome {
    /// Keep the updated entry.
    Keep(Box<Managed>),
    /// The index was deleted.
    Deleted,
}

/// What the actions that go on between runs need from the node.
pub trait Api: Snapshots + Merges {}

impl<T: Snapshots + Merges> Api for T {}

/// Steps every managed index once as of `now_ms`; snapshots and force merges go through `api`. Entries of
/// deleted indices are dropped. Returns a line for each index whose step failed.
///
/// A repository may take minutes not to answer, so the snapshot actions run first, while others may change metadata:
/// what they did to an index is kept if its entry is then still the same.
pub fn run_all(engine: &Engine, now_ms: i64, api: &dyn Api) -> Vec<String> {
    if !engine.is_recovered() {
        return Vec::new();
    }
    let store = engine.ism();
    let unread = || vec!["the ISM state cannot be read".to_owned()];
    let Ok(managed) = store.all_managed() else {
        return unread();
    };
    if managed.is_empty() {
        return Vec::new();
    }
    let index_of = |name: &str, entry: &Managed| {
        let meta = engine.catalog().get(name);
        meta.filter(|meta| meta.uuid == entry.uuid)
    };
    let mut snapshotted = BTreeMap::new();
    for (name, entry) in managed {
        if takes_snapshot(&entry)
            && let Some(meta) = index_of(&name, &entry)
        {
            let next = step(engine, &meta, entry.clone(), now_ms, api);
            snapshotted.insert(name, (entry, next));
        }
    }
    let mut failures = Vec::new();
    let changed = peers::change(engine.peers().as_deref(), &mut || {
        let Ok(managed) = store.all_managed() else {
            failures = unread();
            return Ok(());
        };
        for (name, entry) in managed {
            let uuid = entry.uuid.clone();
            let next = match index_of(&name, &entry) {
                None => Ok(Outcome::Deleted),
                Some(_) if takes_snapshot(&entry) => match snapshotted.remove(&name) {
                    Some((before, next)) if before == entry => next,
                    // Its next run takes the snapshot.
                    _ => continue,
                },
                Some(meta) => step(engine, &meta, entry, now_ms, api),
            };
            let result = match next {
                Ok(Outcome::Keep(next)) => store.record(&name, &uuid, Some(*next)),
                Ok(Outcome::Deleted) => store.record(&name, &uuid, None),
                Err(err) => Err(err),
            };
            if let Err(err) = result {
                failures.push(format!("index [{name}]: {}", err.reason));
            }
        }
        Ok(())
    });
    if let Err(reason) = changed {
        failures.push(format!("publishing what changed failed: {reason}"));
    }
    failures
}

/// Whether the next step of `managed` is one of a snapshot action.
fn takes_snapshot(managed: &Managed) -> bool {
    let Some(policy) = managed.policy.as_ref() else {
        return false;
    };
    if managed.failed || managed.policy_completed {
        return false;
    }
    let (state, action) = match (&managed.transition_to, &managed.state) {
        (Some(next), _) => (next, 0),
        (None, Some(state)) => (&state.name, next_action(managed)),
        (None, None) => return false,
    };
    let action = policy
        .state(state)
        .and_then(|state| state.actions.get(action));
    action.is_some_and(|action| matches!(action.kind, ActionKind::Snapshot(_)))
}

/// The place in its state's actions of the one `managed` runs next.
fn next_action(managed: &Managed) -> usize {
    match (&managed.action, &managed.step) {
        (Some(action), Some(step)) if action_done(step) => action.index + 1,
        (Some(action), _) => action.index,
        (None, _) => 0,
    }
}

pub(super) fn message(text: &str) -> Map<String, Value> {
    let mut info = Map::new();
    info.insert("message".to_owned(), json!(text));
    info
}

fn step(
    engine: &Engine,
    meta: &IndexMeta,
    mut managed: Managed,
    now_ms: i64,
    api: &dyn Api,
) -> Result<Outcome, IndexError> {
    let Some(policy) = managed.policy.clone() else {
        let Some((policy, seq_no)) = engine.ism().policy(&managed.policy_id)? else {
            managed.failed = true;
            managed.info = message(&format!(
                "Fail to load policy: {} with seqNo null primaryTerm null",
                managed.policy_id
            ));
            return Ok(Outcome::Keep(Box::new(managed)));
        };
        managed.state = Some(Phase {
            name: policy.default_state.clone(),
            start_time: now_ms,
        });
        managed.info = message(&format!("Successfully initialized policy: {}", policy.id));
        managed.policy = Some(policy);
        managed.policy_seq_no = seq_no;
        return Ok(Outcome::Keep(Box::new(managed)));
    };
    if managed.failed || managed.policy_completed {
        return Ok(Outcome::Keep(Box::new(managed)));
    }
    if let Some(next) = managed.transition_to.take() {
        managed.state = Some(Phase {
            name: next,
            start_time: now_ms,
        });
        managed.action = None;
        managed.step = None;
    }
    let state_name = managed
        .state
        .as_ref()
        .map(|state| state.name.clone())
        .unwrap_or_default();
    let Some(state) = policy.state(&state_name) else {
        return Ok(Outcome::Keep(Box::new(managed)));
    };
    let next_action = next_action(&managed);
    if let Some(action) = state.actions.get(next_action) {
        if managed
            .action
            .as_ref()
            .is_none_or(|current| current.index != next_action)
        {
            managed.action = Some(ActionMeta {
                name: action.name().to_owned(),
                start_time: now_ms,
                index: next_action,
                failed: false,
            });
            managed.consumed_retries = 0;
            managed.snapshot_name = None;
            managed.max_num_segments = None;
        }
        if timed_out(&mut managed, action, now_ms) {
            return Ok(Outcome::Keep(Box::new(managed)));
        }
        return act(engine, meta, managed, action, now_ms, api);
    }
    transition(engine, meta, &policy, &mut managed, now_ms)?;
    Ok(Outcome::Keep(Box::new(managed)))
}

/// Fails the index's policy when `action` has gone on for longer than its `timeout`. Answers whether it has.
fn timed_out(managed: &mut Managed, action: &Action, now_ms: i64) -> bool {
    let limit = action.timeout.as_deref().map(millis);
    let Some(running) = &mut managed.action else {
        return false;
    };
    if limit.is_none_or(|limit| now_ms.saturating_sub(running.start_time) <= limit) {
        return false;
    }
    running.failed = true;
    managed.failed = true;
    managed.info = message("Action timed out");
    if let Some(step) = &mut managed.step {
        "timed_out".clone_into(&mut step.status);
    }
    true
}

/// The time value `text` in milliseconds.
fn millis(text: &str) -> i64 {
    units::time_ms(text)
        .and_then(|ms| i64::try_from(ms).ok())
        .unwrap_or(i64::MAX)
}

/// Runs the next step of `action`.
fn act(
    engine: &Engine,
    meta: &IndexMeta,
    mut managed: Managed,
    action: &Action,
    now_ms: i64,
    api: &dyn Api,
) -> Result<Outcome, IndexError> {
    let name = &meta.name;
    let retries = action.retry.count;
    match &action.kind {
        ActionKind::Delete => match engine.delete_indices(name) {
            Ok(_) => return Ok(Outcome::Deleted),
            // A data stream's newest backing index stays.
            Err(err) if err.kind == ErrorKind::IllegalArgumentException => {
                managed.step = Some(Step {
                    name: "attempt_delete".to_owned(),
                    start_time: now_ms,
                    status: "failed".to_owned(),
                });
                count_failure(&mut managed, retries);
                managed.info = message(&format!("Failed to delete index [index={name}]"));
                managed.info.insert("cause".to_owned(), err.reason.into());
            }
            Err(err) => return Err(err),
        },
        ActionKind::Rollover(rollover) => {
            attempt_rollover(engine, meta, &mut managed, rollover, retries, now_ms);
        }
        ActionKind::Snapshot(snapshot) => {
            snapshot::run(meta, &mut managed, snapshot, retries, now_ms, api);
        }
        ActionKind::ForceMerge(segments) => {
            force_merge::run(
                engine,
                meta,
                &mut managed,
                (*segments, retries),
                now_ms,
                api,
            );
        }
        kind => actions::run(engine, name, &mut managed, kind, retries, now_ms),
    }
    Ok(Outcome::Keep(Box::new(managed)))
}

/// Whether the step ends its action: the last step of the action completed, or the state's transitions are being
/// checked, which follow its actions.
fn action_done(step: &Step) -> bool {
    step.name == TRANSITION_STEP
        || (step.status == "completed"
            && ![
                snapshot::ATTEMPT,
                force_merge::READ_ONLY_STEP,
                force_merge::CALL,
            ]
            .contains(&step.name.as_str()))
}

/// The step that checks a state's transitions.
const TRANSITION_STEP: &str = "attempt_transition_step";

/// Counts a failed attempt; past the action's `retries` the index's policy fails.
pub(super) fn count_failure(managed: &mut Managed, retries: u64) {
    managed.consumed_retries += 1;
    if managed.consumed_retries > retries {
        managed.failed = true;
        if let Some(action) = &mut managed.action {
            action.failed = true;
        }
    }
}

/// Checks the state's transitions in order; the first one met sets the state to enter on the next run.
fn transition(
    engine: &Engine,
    meta: &IndexMeta,
    policy: &Policy,
    managed: &mut Managed,
    now_ms: i64,
) -> Result<(), IndexError> {
    let name = &meta.name;
    let state_name = managed
        .state
        .as_ref()
        .map(|state| state.name.clone())
        .unwrap_or_default();
    let Some(state) = policy.state(&state_name) else {
        return Ok(());
    };
    if state.transitions.is_empty() {
        managed.policy_completed = true;
        managed.info = message(&format!("Policy has completed. [index={name}]"));
        return Ok(());
    }
    let (docs, bytes) = if !state.transitions.iter().any(Transition::counts) {
        (0, 0)
    } else if meta.closed {
        managed.step = Some(Step {
            name: TRANSITION_STEP.to_owned(),
            start_time: now_ms,
            status: "failed".to_owned(),
        });
        managed.info = message(&format!("Failed to transition index [index={name}]"));
        managed.info.insert("cause".to_owned(), "closed".into());
        count_failure(managed, Retry::default().count);
        return Ok(());
    } else {
        let (_, docs, bytes) = engine.stats_of(name)?;
        (docs, bytes)
    };
    let age = now_ms.saturating_sub(i64::try_from(meta.creation_date).unwrap_or(i64::MAX));
    let since_rollover = managed.rollover_time.map(|at| now_ms.saturating_sub(at));
    let met = |condition: &Option<Condition>| match condition {
        None | Some(Condition::Always) => true,
        Some(Condition::MinIndexAge(text)) => age >= millis(text),
        Some(Condition::MinDocCount(min)) => docs >= *min,
        Some(Condition::MinSize(text)) => bytes >= units::bytes(text).unwrap_or(u64::MAX),
        Some(Condition::MinRolloverAge(text)) => {
            since_rollover.is_some_and(|since| since >= millis(text))
        }
    };
    let chosen = state
        .transitions
        .iter()
        .find(|transition| met(&transition.conditions));
    let (text, status) = match chosen {
        Some(transition) => (
            format!("Transitioning to {} [index={name}]", transition.state_name),
            "completed",
        ),
        None => (
            format!("Evaluating transition conditions [index={name}]"),
            "condition_not_met",
        ),
    };
    managed.info = message(&text);
    managed.transition_to = chosen.map(|transition| transition.state_name.clone());
    managed.step = Some(Step {
        name: TRANSITION_STEP.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    Ok(())
}

/// The rollover action: rolls the index's `rollover_alias` over when the index is its write index and a condition is
/// met. A failure is retried on the next runs, up to the action's `retry.count`.
fn attempt_rollover(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Rollover,
    retries: u64,
    now_ms: i64,
) {
    let name = &meta.name;
    let mut step = |status: &str| {
        managed.step = Some(Step {
            name: "attempt_rollover".to_owned(),
            start_time: now_ms,
            status: status.to_owned(),
        });
    };
    if managed.rolled_over {
        step("completed");
        managed.info = message(&format!(
            "Index has already been rolled over [index={name}]"
        ));
        return;
    }
    // As in the plugin, a backing index rolls its data stream over, whatever its settings say.
    let target = meta.stream().or(meta.settings.rollover_alias.as_deref());
    let result = match target {
        None => Err(format!(
            "Missing rollover_alias index setting [index={name}]"
        )),
        Some(alias) => match engine.catalog().write_index(alias) {
            Ok(write) if write == *name => rollover::run(
                engine,
                alias,
                None,
                &Request {
                    conditions: action.conditions(),
                    create_body: Map::new(),
                },
                false,
                now_ms,
            )
            .map_err(|err| match meta.stream() {
                Some(stream) => format!(
                    "Failed to rollover data stream [data_stream={stream}]: {}",
                    err.reason
                ),
                None => format!("Failed to rollover index [index={name}]: {}", err.reason),
            }),
            _ => Err(format!(
                "Rollover alias [{alias}] does not point to [index={name}] as its write index"
            )),
        },
    };
    let conditions = conditions_info(engine, meta, action, now_ms);
    match result {
        Ok(outcome) if outcome.rolled_over => {
            step("completed");
            managed.rolled_over = true;
            managed.rollover_time = Some(now_ms);
            managed.info = message(&match meta.stream() {
                Some(stream) => format!(
                    "Successfully rolled over data stream [data_stream={stream} index={name}]"
                ),
                None => format!("Successfully rolled over index [index={name}]"),
            });
            managed.rolled_over_index_name = Some(outcome.new_index);
        }
        Ok(_) => {
            step("condition_not_met");
            managed.info = message(&format!("Pending rollover of index [index={name}]"));
        }
        Err(reason) => {
            step("failed");
            count_failure(managed, retries);
            managed.info = message(&reason);
            return;
        }
    }
    if !conditions.is_empty() {
        managed
            .info
            .insert("conditions".to_owned(), Value::Object(conditions));
    }
}

/// `info.conditions`: each given condition and the index's current value.
fn conditions_info(
    engine: &Engine,
    meta: &IndexMeta,
    action: &Rollover,
    now_ms: i64,
) -> Map<String, Value> {
    let (_, docs, bytes) = engine.stats_of(&meta.name).unwrap_or_default();
    let age = now_ms.saturating_sub(i64::try_from(meta.creation_date).unwrap_or(i64::MAX));
    let mut out = Map::new();
    let mut put = |key: &str, condition: Value, current: Value| {
        out.insert(
            key.to_owned(),
            json!({"condition": condition, "current": current}),
        );
    };
    if let Some(text) = &action.min_index_age {
        put("min_index_age", json!(text), json!(format!("{age}ms")));
    }
    if let Some(min) = action.min_doc_count {
        put("min_doc_count", json!(min), json!(docs));
    }
    if let Some(text) = &action.min_size {
        put("min_size", json!(text), json!(format!("{bytes}b")));
    }
    if let Some(text) = &action.min_primary_shard_size {
        put(
            "min_primary_shard_size",
            json!(text),
            json!(format!("{bytes}b")),
        );
    }
    out
}

#[cfg(test)]
mod tests;
