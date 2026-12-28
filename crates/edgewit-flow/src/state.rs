//! How far a workflow is, and what it made.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How far a workflow is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Stage {
    #[default]
    NotStarted,
    Provisioning,
    Completed,
    Failed,
}

impl Stage {
    /// What `provisioning_progress` says.
    #[must_use]
    pub const fn progress(self) -> &'static str {
        match self {
            Self::NotStarted => "NOT_STARTED",
            Self::Provisioning => "IN_PROGRESS",
            Self::Completed => "DONE",
            Self::Failed => "FAILED",
        }
    }
}

/// Something that a step made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resource {
    pub workflow_step_name: String,
    pub workflow_step_id: String,
    /// What its id is called, such as `model_id`.
    pub resource_type: String,
    pub resource_id: String,
}

impl Resource {
    /// How messages name it.
    #[must_use]
    pub fn named(&self) -> String {
        format!("{} {}", self.resource_type, self.resource_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub stage: Stage,
    pub error: Option<String>,
    /// Milliseconds since 1970, as `end`.
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub resources: Vec<Resource>,
}

impl State {
    /// The state of the workflow `id` as the API shows it, with the progress and the times when `all` is asked for.
    #[must_use]
    pub fn show(&self, id: &str, all: bool) -> Value {
        let mut shown = json!({"workflow_id": id, "state": self.stage});
        if let Some(error) = &self.error {
            shown["error"] = error.as_str().into();
        }
        if !self.resources.is_empty() {
            shown["resources_created"] = json!(self.resources);
        }
        if all {
            shown["provisioning_progress"] = self.stage.progress().into();
            let times = [
                ("provision_start_time", self.start),
                ("provision_end_time", self.end),
            ];
            for (name, time) in times {
                if let Some(time) = time {
                    shown[name] = time.into();
                }
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests;
