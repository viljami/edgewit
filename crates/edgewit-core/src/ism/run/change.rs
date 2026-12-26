//! An index goes to another policy.

use super::{ActionMeta, TRANSITION, message};
use crate::{
    engine::Engine,
    error::IndexError,
    ism::{change::fail, managed::Managed},
};

/// Gives `managed` the policy it waits for; `at_end` when the actions of its state are done.
pub(super) fn run(
    engine: &Engine,
    managed: &mut Managed,
    at_end: bool,
    now_ms: i64,
) -> Result<(), IndexError> {
    let Some(mut change) = managed.change.take() else {
        return Ok(());
    };
    let Some((mut policy, seq_no)) = engine.ism().policy(&change.policy_id)? else {
        let why = format!("Failed to load change policy: {}", change.policy_id);
        managed.change = Some(change);
        fail(managed, &why);
        return Ok(());
    };
    if !at_end && !change.does_the_same(managed, &policy) {
        // The policy was replaced since the request: the change waits for the last action after all.
        change.is_safe = false;
        managed.change = Some(change);
        return Ok(());
    }
    if at_end {
        managed.action = Some(ActionMeta {
            start_time: Some(now_ms),
            ..transition(managed, now_ms)
        });
    }
    managed.info = message(&format!("Attempting to change policy to {}", policy.id));
    managed.step = None;
    managed.transition_to = change.state;
    managed.policy_id.clone_from(&policy.id);
    managed.policy_seq_no = seq_no;
    policy.user = change.user;
    managed.policy = Some(policy);
    Ok(())
}

/// What `explain` shows as the action while an index waits for a transition.
pub(super) fn transition(managed: &Managed, now_ms: i64) -> ActionMeta {
    match &managed.action {
        Some(action) if action.name == TRANSITION => ActionMeta {
            start_time: action.start_time.or(Some(now_ms)),
            ..action.clone()
        },
        before => ActionMeta {
            name: TRANSITION.to_owned(),
            start_time: Some(now_ms),
            index: before.as_ref().map_or(0, |action| action.index + 1),
            failed: false,
        },
    }
}
