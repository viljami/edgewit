//! Steps each managed index through its policy (ADR 0016), one step per run as OpenSearch's ISM runner does:
//! initialize the policy, run the state's next action, check the state's transitions, enter the next state.

mod change;
mod facts;
mod rollover;
pub mod simulate;
mod transition;

use std::{cell::OnceCell, collections::BTreeMap};

use serde_json::{Map, Value, json};

use super::{
    Action, ActionKind, Retry, actions,
    budget::{Disks, Usage},
    calls::{AsUser, Calls, Channels},
    force_merge::{self, Merges},
    history::{self, History},
    jobs,
    managed::{ActionMeta, Managed, Phase, Step},
    notification, rules, shrink, snapshot,
};
use crate::{
    catalog::IndexMeta,
    engine::{Engine, peers},
    error::{ErrorKind, IndexError},
    sm::run::Snapshots,
    units,
};

/// What a step did to the index.
enum Outcome {
    /// Keep the updated entry.
    Keep(Box<Managed>),
    /// The index was deleted: by its policy, whose last step this is, or by somebody else.
    Deleted(Option<Box<Managed>>),
}

/// What the actions that go on between runs need from the node.
pub trait Api: Snapshots + Merges + Disks + Calls + Channels + History {}

impl<T: Snapshots + Merges + Disks + Calls + Channels + History> Api for T {}

/// One run over the managed indices.
struct Run<'a> {
    engine: &'a Engine,
    now_ms: i64,
    api: &'a dyn Api,
    /// What the indices take, once a transition asks.
    usage: OnceCell<Usage>,
}

impl Run<'_> {
    fn usage(&self) -> Result<&Usage, IndexError> {
        if let Some(usage) = self.usage.get() {
            return Ok(usage);
        }
        let usage = Usage::of(self.engine, self.api)?;
        Ok(self.usage.get_or_init(|| usage))
    }
}

/// Steps every managed index once as of `now_ms`; snapshots, force merges and the sizes of disks go through `api`. Entries of
/// deleted indices are dropped. Returns a line for each index whose step failed.
///
/// A repository or a channel may take minutes not to answer, and jobs change metadata of their own, so the actions that
/// need them run first, while others may change metadata: what they did to an index is kept if its entry is then still the same.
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
    let run = Run {
        engine,
        now_ms,
        api,
        usage: OnceCell::new(),
    };
    let mut asked = BTreeMap::new();
    for (name, entry) in managed {
        if goes_out(&entry)
            && let Some(meta) = index_of(&name, &entry)
        {
            let next = step(&run, &meta, entry.clone());
            asked.insert(name, (entry, next));
        }
    }
    let mut failures = Vec::new();
    let mut failed = Vec::new();
    let mut steps = Vec::new();
    let changed = peers::change(engine.peers().as_deref(), &mut || {
        let Ok(managed) = store.all_managed() else {
            failures = unread();
            return Ok(());
        };
        for (name, entry) in managed {
            let last = entry.clone();
            let next = match index_of(&name, &entry) {
                None => Ok(Outcome::Deleted(None)),
                Some(_) if goes_out(&entry) => match asked.remove(&name) {
                    Some((before, next)) if before == entry => next,
                    // Its next run does it.
                    _ => continue,
                },
                Some(meta) => step(&run, &meta, entry),
            };
            let result = match next {
                Ok(Outcome::Keep(next)) => {
                    if next.failed && !last.failed {
                        failed.push((name.clone(), (*next).clone()));
                    }
                    if *next != last {
                        steps.extend(history::document(&name, &next, now_ms));
                    }
                    store.record(&name, &last.uuid, Some(*next))
                }
                Ok(Outcome::Deleted(next)) => {
                    let next = next.as_deref();
                    steps.extend(next.and_then(|next| history::document(&name, next, now_ms)));
                    store.record(&name, &last.uuid, None)
                }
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
    let sent = failed
        .iter()
        .map(|(name, managed)| notification::tell(name, managed, api));
    failures.extend(sent.filter_map(Result::err));
    if history::get().rolling.enabled
        && !steps.is_empty()
        && let Err(reason) = api.keep(&steps)
    {
        failures.push(format!("the history cannot be written: {reason}"));
    }
    failures
}

/// Whether the next step of `managed` asks something else than its engine: a repository, a channel or the node's API.
fn goes_out(managed: &Managed) -> bool {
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
    action.is_some_and(|action| {
        matches!(
            action.kind,
            ActionKind::Snapshot(_)
                | ActionKind::Notification(_)
                | ActionKind::Rollup(_)
                | ActionKind::Transform(_)
                | ActionKind::Shrink(_)
        )
    })
}

/// The place in its state's actions of the one `managed` runs next.
fn next_action(managed: &Managed) -> usize {
    match (&managed.action, &managed.step) {
        // The state's actions are done: this is no place of one.
        (Some(action), _) if action.name == TRANSITION => usize::MAX,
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

/// Runs the next step of `managed`. A step that goes on or is tried again keeps the time when it started.
fn step(run: &Run<'_>, meta: &IndexMeta, managed: Managed) -> Result<Outcome, IndexError> {
    let (before, retries) = (managed.step.clone(), managed.consumed_retries);
    let mut outcome = advance(run, meta, managed)?;
    if let Outcome::Keep(managed) = &mut outcome
        && managed.consumed_retries > retries
    {
        managed.last_retry_time = Some(run.now_ms);
    }
    if let Outcome::Keep(managed) = &mut outcome
        && let (Some(before), Some(now)) = (before, &mut managed.step)
        && before.name == now.name
        && before.status != "completed"
    {
        now.start_time = before.start_time;
    }
    Ok(outcome)
}

/// Notes that `managed` is at `action`, the one at `index` of its state.
fn begin(managed: &mut Managed, action: &Action, index: usize, now_ms: i64) {
    managed.action = Some(ActionMeta {
        name: action.name().to_owned(),
        start_time: Some(now_ms),
        index,
        failed: false,
    });
    managed.consumed_retries = 0;
    managed.last_retry_time = None;
    managed.snapshot_name = None;
    managed.max_num_segments = None;
    managed.job_kind = None;
    managed.job_id = None;
    managed.copy = None;
    managed.failed_job = None;
}

fn advance(run: &Run<'_>, meta: &IndexMeta, mut managed: Managed) -> Result<Outcome, IndexError> {
    let Run {
        engine,
        now_ms,
        api,
        ..
    } = *run;
    let Some(policy) = managed.policy.clone() else {
        let change = managed.change.take();
        if let Some(change) = &change {
            managed.policy_id.clone_from(&change.policy_id);
        }
        let Some((mut policy, seq_no)) = engine.ism().policy(&managed.policy_id)? else {
            managed.failed = true;
            managed.info = message(&format!(
                "Fail to load policy: {} with seqNo null primaryTerm null",
                managed.policy_id
            ));
            return Ok(Outcome::Keep(Box::new(managed)));
        };
        let state = change.and_then(|change| {
            policy.user = change.user;
            change.state
        });
        managed.state = Some(Phase {
            name: state.unwrap_or_else(|| policy.default_state.clone()),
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
        if policy.state(&next).is_none() {
            let why = format!("Failed to find state={next} in policy={}", policy.id);
            super::change::fail(&mut managed, &why);
            managed.transition_to = Some(next);
            return Ok(Outcome::Keep(Box::new(managed)));
        }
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
        let since = managed.state.as_ref().map_or(0, |state| state.start_time);
        let state = format!("StateMetaData(name={state_name}, startTime={since})");
        let why = format!("Failed to find state={state} in policy={}", policy.id);
        super::change::fail(&mut managed, &why);
        return Ok(Outcome::Keep(Box::new(managed)));
    };
    let next_action = next_action(&managed);
    let action = state.actions.get(next_action);
    if super::change::is_due(&managed, action.is_some()) {
        change::run(engine, &mut managed, action.is_none(), now_ms)?;
        return Ok(Outcome::Keep(Box::new(managed)));
    }
    if let Some(action) = action {
        if managed
            .action
            .as_ref()
            .is_none_or(|current| current.index != next_action)
        {
            if !rules::get().allows(action.name()) {
                let why = format!(
                    "Attempted to execute action={} which is not allowed.",
                    action.name()
                );
                super::change::fail(&mut managed, &why);
                return Ok(Outcome::Keep(Box::new(managed)));
            }
            begin(&mut managed, action, next_action, now_ms);
        }
        if timed_out(&mut managed, action, now_ms) {
            return Ok(Outcome::Keep(Box::new(managed)));
        }
        if rests(&managed, &action.retry, now_ms) {
            return Ok(Outcome::Keep(Box::new(managed)));
        }
        return act(engine, meta, managed, action, now_ms, api);
    }
    transition::run(run, meta, &policy, &mut managed)?;
    Ok(Outcome::Keep(Box::new(managed)))
}

/// Whether the action of `managed`, which failed, waits for its next try.
fn rests(managed: &Managed, retry: &Retry, now_ms: i64) -> bool {
    retry.waits(managed.consumed_retries, managed.last_retry_time, now_ms)
}

/// Fails the index's policy when `action` has gone on for longer than its `timeout`. Answers whether it has.
fn timed_out(managed: &mut Managed, action: &Action, now_ms: i64) -> bool {
    let limit = action.timeout.as_deref().map(millis);
    let Some(running) = &mut managed.action else {
        return false;
    };
    let start = *running.start_time.get_or_insert(now_ms);
    if limit.is_none_or(|limit| now_ms.saturating_sub(start) <= limit) {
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
pub(super) fn millis(text: &str) -> i64 {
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
    let policy = managed.policy.clone();
    let user = policy.as_ref().and_then(|policy| policy.user.as_ref());
    match &action.kind {
        ActionKind::Delete => match engine.delete_indices(name) {
            Ok(_) => {
                managed.step = Some(Step {
                    name: "attempt_delete".to_owned(),
                    start_time: now_ms,
                    status: "completed".to_owned(),
                });
                managed.info = message(&format!("Successfully deleted index [index={name}]"));
                return Ok(Outcome::Deleted(Some(Box::new(managed))));
            }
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
            rollover::attempt(engine, meta, &mut managed, rollover, retries, now_ms);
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
        ActionKind::Notification(notification) => {
            notification::run(name, &mut managed, notification, retries, now_ms, api);
        }
        ActionKind::Rollup(job) | ActionKind::Transform(job) => {
            let kind = match action.kind {
                ActionKind::Rollup(_) => &jobs::ROLLUP,
                _ => &jobs::TRANSFORM,
            };
            jobs::run(
                (kind, job),
                name,
                &mut managed,
                retries,
                now_ms,
                &AsUser { api, user },
            );
        }
        ActionKind::Shrink(shrink) => {
            let api = AsUser { api, user };
            shrink::run(engine, (name, shrink), &mut managed, retries, now_ms, &api);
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
                jobs::ROLLUP.attempt,
                jobs::TRANSFORM.attempt,
                shrink::PREPARE,
                shrink::START,
            ]
            .contains(&step.name.as_str()))
}

/// The step that checks a state's transitions.
/// What `explain` names as the action of an index that waits for a transition.
pub(super) const TRANSITION: &str = "transition";
pub(super) const TRANSITION_STEP: &str = "attempt_transition_step";

/// Counts a failed attempt; past the action's `retries` the index's policy fails.
pub(super) fn count_failure(managed: &mut Managed, retries: u64) {
    if managed.consumed_retries < retries {
        managed.consumed_retries += 1;
        return;
    }
    managed.failed = true;
    if let Some(action) = &mut managed.action {
        action.failed = true;
    }
}

#[cfg(test)]
mod tests;
