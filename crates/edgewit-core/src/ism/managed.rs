//! Where a managed index is in its policy (ADR 0016), and how `explain` shows it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Policy, SCHEMA_VERSION,
    change::Change,
    jobs,
    run::TRANSITION,
    shrink::{self, Copy},
};

/// An index a policy manages, and where it is in the policy.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Managed {
    pub uuid: String,
    pub policy_id: String,
    /// The policy as it was when the index was initialized: later changes to the policy do not reach it.
    pub policy: Option<Policy>,
    pub policy_seq_no: u64,
    pub creation_date: i64,
    pub state: Option<Phase>,
    /// The state the last transition chose; entered on the next run.
    pub transition_to: Option<String>,
    pub action: Option<ActionMeta>,
    pub step: Option<Step>,
    pub rolled_over: bool,
    pub rolled_over_index_name: Option<String>,
    /// When the index was rolled over, for `min_rollover_age`.
    pub rollover_time: Option<i64>,
    /// The snapshot the current snapshot action started: its `action_properties`.
    pub snapshot_name: Option<String>,
    /// How far the current force merge action merges: its `action_properties`.
    pub max_num_segments: Option<u32>,
    /// `rollup` or `transform`, once the current action has tried to make such a job.
    pub job_kind: Option<String>,
    /// The job it made.
    pub job_id: Option<String>,
    /// The same id, once that job has failed.
    pub failed_job: Option<String>,
    /// The copy that the current shrink action makes.
    pub copy: Option<Copy>,
    /// The policy that the index goes to next.
    pub change: Option<Change>,
    pub failed: bool,
    pub consumed_retries: u64,
    /// When the current action was last found to need another try.
    pub last_retry_time: Option<i64>,
    pub policy_completed: bool,
    pub info: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase {
    pub name: String,
    pub start_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionMeta {
    pub name: String,
    /// `None` once a failed action is to be tried again.
    pub start_time: Option<i64>,
    pub index: usize,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub start_time: i64,
    /// `completed`, `condition_not_met`, `failed` or `timed_out`.
    pub status: String,
}

impl Managed {
    /// The index's `explain` entry.
    #[must_use]
    pub fn explain(&self, name: &str, show_policy: bool) -> Value {
        let mut out = Map::new();
        let mut put = |key: &str, value: Value| {
            out.insert(key.to_owned(), value);
        };
        put(
            "index.plugins.index_state_management.policy_id",
            json!(self.policy_id),
        );
        put(
            "index.opendistro.index_state_management.policy_id",
            json!(self.policy_id),
        );
        put("index", json!(name));
        put("index_uuid", json!(self.uuid));
        put("policy_id", json!(self.policy_id));
        if self.policy.is_some() || self.failed {
            put("policy_seq_no", json!(self.policy_seq_no));
            put("policy_primary_term", json!(1));
            let tried = |step: &Step| step.name == "attempt_rollover";
            if self.rolled_over || self.step.as_ref().is_some_and(tried) {
                put("rolled_over", json!(self.rolled_over));
                if let Some(next) = &self.rolled_over_index_name {
                    put("rolled_over_index_name", json!(next));
                }
            }
            put("index_creation_date", json!(self.creation_date));
            if self.policy_completed {
                put("policy_completed", json!(true));
            } else {
                self.explain_step(&mut put);
            }
        }
        // The plugin runs no job for it any more.
        put("enabled", json!(!self.failed && !self.policy_completed));
        if show_policy && let Some(policy) = &self.policy {
            put("policy", policy.render(SCHEMA_VERSION));
        }
        Value::Object(out)
    }

    /// Where the index is in the policy, each part given to `put` with its name.
    fn explain_step(&self, put: &mut impl FnMut(&str, Value)) {
        if let Some(next) = &self.transition_to {
            put("transition_to", json!(next));
        } else if let Some(state) = &self.state {
            put(
                "state",
                json!({"name": state.name, "start_time": state.start_time}),
            );
        }
        if let (None, Some(action)) = (&self.transition_to, &self.action) {
            let index = if action.name == TRANSITION {
                json!(-1)
            } else {
                json!(action.index)
            };
            let mut shown = json!({
                "name": action.name,
                "start_time": action.start_time,
                "index": index,
                "failed": action.failed,
                "consumed_retries": self.consumed_retries,
                "last_retry_time": self.last_retry_time.unwrap_or(0),
            });
            if let Some(snapshot) = &self.snapshot_name {
                shown["action_properties"] = json!({"snapshot_name": snapshot});
            }
            if let Some(segments) = self.max_num_segments {
                shown["action_properties"] = json!({"max_num_segments": segments});
            }
            if let Some(kind) = &self.job_kind {
                let id = self.job_id.as_deref();
                shown["action_properties"] = jobs::properties(kind, id, self.failed_job.is_some());
            }
            if let Some(copy) = &self.copy {
                shown["action_properties"] = shrink::properties(copy);
            }
            put("action", shown);
        }
        if let (None, Some(step)) = (&self.transition_to, &self.step) {
            put(
                "step",
                json!({"name": step.name, "start_time": step.start_time, "step_status": step.status}),
            );
        }
        // The plugin counts here what went wrong with the policy itself, not with an action.
        let of_action = self.action.as_ref().is_some_and(|action| action.failed);
        put(
            "retry_info",
            json!({"failed": self.failed && !of_action, "consumed_retries": 0}),
        );
        put("info", Value::Object(self.info.clone()));
    }
}

/// The `explain` entry of an index no policy manages.
#[must_use]
pub fn unmanaged() -> Value {
    json!({
        "index.plugins.index_state_management.policy_id": null,
        "index.opendistro.index_state_management.policy_id": null,
        "enabled": null,
    })
}
