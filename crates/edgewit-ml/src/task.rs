//! What became of registering or deploying a model. Edgewit has done it by the time it answers, so every task is
//! completed.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A task as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub model_id: String,
    pub task_type: String,
    pub function_name: String,
    pub worker_node: Vec<String>,
    pub create_time: i64,
    pub is_async: bool,
}

impl Task {
    /// The task as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        shown["state"] = json!("COMPLETED");
        shown["last_update_time"] = json!(self.create_time);
        shown
    }
}
