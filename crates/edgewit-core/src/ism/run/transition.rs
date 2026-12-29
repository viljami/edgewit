//! The end of a state: which of its transitions an index takes.

use serde_json::{Map, Value, json};

use super::{Run, TRANSITION_STEP, change, count_failure, facts::Facts, message, rests};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    ism::{
        Condition, Policy, Retry, Transition,
        managed::{Managed, Step},
    },
    units,
};

/// Checks the state's transitions in order; the first one met sets the state to enter on the next run.
pub(super) fn run(
    run: &Run<'_>,
    meta: &IndexMeta,
    policy: &Policy,
    managed: &mut Managed,
) -> Result<(), IndexError> {
    let Run { engine, now_ms, .. } = *run;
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
    if managed
        .step
        .as_ref()
        .is_none_or(|step| step.name != TRANSITION_STEP)
    {
        managed.consumed_retries = 0;
        managed.last_retry_time = None;
    }
    if rests(managed, &Retry::default(), now_ms) {
        return Ok(());
    }
    managed.action = Some(change::transition(managed, now_ms));
    if meta.closed && state.transitions.iter().any(Transition::counts) {
        managed.step = Some(Step {
            name: TRANSITION_STEP.to_owned(),
            start_time: now_ms,
            status: "failed".to_owned(),
        });
        managed.info = message(&format!("Failed to transition index [index={name}]"));
        managed.info.insert("cause".to_owned(), "closed".into());
        count_failure(managed, Retry::default().count);
        return Ok(());
    }
    let facts = Facts::of(engine, meta, managed, state, now_ms)?;
    let mut shown = Map::new();
    let mut met = |condition: &Condition| -> Result<bool, IndexError> {
        if let Some(judged) = facts.judge(condition) {
            return Ok(judged.met);
        }
        let usage = run.usage()?;
        let (of, uuid) = (&managed.policy_id, &meta.uuid);
        let (text, found) = match condition {
            Condition::MaxTotalSize(text) => (text, usage.over_total(of, uuid, text)),
            Condition::MinFreeDisk(text) => (text, usage.short_of_free(of, uuid, text)),
            _ => return Ok(false),
        };
        if let Some((name, _)) = condition.since() {
            let current = found.current.map(units::bytes_text);
            let current = json!({"condition": text, "current": current});
            shown.insert(name.to_owned(), current);
        }
        Ok(found.met)
    };
    let mut chosen = None;
    for transition in &state.transitions {
        if transition.conditions.as_ref().map_or(Ok(true), &mut met)? {
            chosen = Some(transition);
            break;
        }
    }
    let next = chosen.map(|transition| transition.state_name.clone());
    conclude(managed, name, next, shown, now_ms);
    Ok(())
}

/// Notes the state to enter `next`, or that the index waits on, and what the conditions `shown` found.
fn conclude(
    managed: &mut Managed,
    name: &str,
    next: Option<String>,
    shown: Map<String, Value>,
    now_ms: i64,
) {
    let (text, status) = match &next {
        Some(next) => (
            format!("Transitioning to {next} [index={name}]"),
            "completed",
        ),
        None => (
            format!("Evaluating transition conditions [index={name}]"),
            "condition_not_met",
        ),
    };
    managed.info = message(&text);
    if !shown.is_empty() {
        managed
            .info
            .insert("conditions".to_owned(), Value::Object(shown));
    }
    managed.transition_to = next;
    managed.step = Some(Step {
        name: TRANSITION_STEP.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
}

#[cfg(test)]
mod tests;
