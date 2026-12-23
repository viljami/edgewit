//! The end of a state: which of its transitions an index takes.

use serde_json::{Map, Value, json};

use super::{Run, TRANSITION_STEP, count_failure, message, millis};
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
    let mut shown = Map::new();
    let mut met = |condition: &Condition| -> Result<bool, IndexError> {
        Ok(match condition {
            Condition::Always => true,
            Condition::MinIndexAge(text) => age >= millis(text),
            Condition::MinDocCount(min) => docs >= *min,
            Condition::MinSize(text) => bytes >= units::bytes(text).unwrap_or(u64::MAX),
            Condition::MinRolloverAge(text) => {
                since_rollover.is_some_and(|since| since >= millis(text))
            }
            Condition::MaxTotalSize(text) | Condition::MinFreeDisk(text) => {
                let usage = run.usage()?;
                let found = if matches!(condition, Condition::MaxTotalSize(_)) {
                    usage.over_total(&managed.policy_id, &meta.uuid, text)
                } else {
                    usage.short_of_free(&managed.policy_id, &meta.uuid, text)
                };
                let current = found.current.map(units::bytes_text);
                let current = json!({"condition": text, "current": current});
                shown.insert(condition.budget().unwrap_or_default().to_owned(), current);
                found.met
            }
        })
    };
    let mut chosen = None;
    for transition in &state.transitions {
        if transition.conditions.as_ref().map_or(Ok(true), &mut met)? {
            chosen = Some(transition);
            break;
        }
    }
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
    if !shown.is_empty() {
        managed
            .info
            .insert("conditions".to_owned(), Value::Object(shown));
    }
    managed.transition_to = chosen.map(|transition| transition.state_name.clone());
    managed.step = Some(Step {
        name: TRANSITION_STEP.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    Ok(())
}

#[cfg(test)]
mod tests;
