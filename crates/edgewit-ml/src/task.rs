//! What became of registering, deploying or training a model, or of running an agent.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    /// It is under way.
    Created,
    #[default]
    Completed,
    Failed,
}

/// A task as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// A model has its id once it is registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    pub task_type: String,
    pub function_name: String,
    #[serde(default)]
    pub state: State,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What an agent answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Map<String, Value>>,
    /// Where the rows that a model learned from were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_type: Option<String>,
    pub worker_node: Vec<String>,
    pub create_time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_update_time: Option<i64>,
    pub is_async: bool,
}

impl Task {
    /// The task as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        shown["last_update_time"] = json!(self.last_update_time.unwrap_or(self.create_time));
        shown
    }
}
