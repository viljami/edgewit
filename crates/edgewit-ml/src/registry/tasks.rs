//! The tasks: what is being done to a model, and what became of it.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::{At, Registry, TASKS};
use crate::{
    Refusal,
    task::{State, Task},
};

/// The most tasks that are kept; the oldest goes first.
pub(super) const MAX_TASKS: usize = 200;

pub(super) const REGISTER: &str = "REGISTER_MODEL";
pub(super) const DEPLOY: &str = "DEPLOY_MODEL";
pub(super) const TRAINING: &str = "TRAINING";
pub(super) const AGENT: &str = "AGENT_EXECUTION";

/// The function of models over the network.
const REMOTE: &str = "REMOTE";

impl Registry {
    /// Keeps a task for something that was done at once, and gives its id.
    pub(super) fn note(&mut self, kind: &str, model: &str, at: At) -> Result<String, Refusal> {
        self.keep(
            Task {
                model_id: Some(model.to_owned()),
                task_type: kind.to_owned(),
                function_name: REMOTE.to_owned(),
                state: State::Completed,
                error: None,
                response: None,
                input_type: None,
                worker_node: vec![at.node.to_owned()],
                create_time: at.now,
                last_update_time: None,
                is_async: kind == DEPLOY,
            },
            at,
        )
    }

    /// Keeps a task for something that is now being done, with a model that has `function`, and gives its id.
    pub(super) fn begin(
        &mut self,
        kind: &str,
        function: &str,
        model: Option<&str>,
        at: At,
    ) -> Result<String, Refusal> {
        self.keep(
            Task {
                model_id: model.map(str::to_owned),
                task_type: kind.to_owned(),
                function_name: function.to_owned(),
                state: State::Created,
                error: None,
                response: None,
                input_type: None,
                worker_node: vec![at.node.to_owned()],
                create_time: at.now,
                last_update_time: None,
                is_async: true,
            },
            at,
        )
    }

    fn keep(&mut self, task: Task, at: At) -> Result<String, Refusal> {
        let id = (at.new_id)()?;
        self.tasks.put(&id, task);
        while self.tasks.entries.len() > MAX_TASKS {
            let oldest = self
                .tasks
                .entries
                .iter()
                .min_by_key(|(_, kept)| kept.seq_no);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            self.tasks.entries.remove(&oldest);
        }
        Ok(id)
    }

    /// Notes what became of the task `id`: it is done, with `model`, or failed for a reason. One that was deleted in the
    /// meantime stays so.
    pub(super) fn end(&mut self, id: &str, model: Option<&str>, error: Option<String>, now: i64) {
        let Some(mut task) = self.tasks.get(id).cloned() else {
            return;
        };
        task.state = if error.is_some() {
            State::Failed
        } else {
            State::Completed
        };
        match error {
            // Agents say it in their answer.
            Some(why) if task.task_type == AGENT => {
                let answer = task.response.get_or_insert_with(Map::new);
                answer.insert("error_message".to_owned(), why.into());
            }
            error => task.error = error,
        }
        task.model_id = model.map(str::to_owned).or(task.model_id);
        task.last_update_time = Some(now);
        self.tasks.put(id, task);
    }

    /// Ends the tasks that `node` started and no longer does, which it does not if they are not among `running`: it was
    /// started again in between.
    pub fn end_lost(&mut self, node: &str, running: &HashSet<String>, now: i64) {
        let is_lost = |id: &String, task: &Task| {
            task.state == State::Created
                && task.worker_node.iter().any(|worker| worker == node)
                && !running.contains(id)
        };
        let lost: Vec<String> = self
            .tasks
            .iter()
            .filter(|(id, task)| is_lost(id, task))
            .map(|(id, _)| id.clone())
            .collect();
        for id in lost {
            let why = "the node was restarted before it was done".to_owned();
            self.end(&id, None, Some(why), now);
        }
    }

    /// The task `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn task(&self, id: &str) -> Result<&Task, Refusal> {
        let task = self.tasks.get(id);
        task.ok_or_else(|| Refusal::status(404, "Failed to find task"))
    }

    /// Removes the task `id`.
    pub fn delete_task(&mut self, id: &str) -> Value {
        self.tasks.remove(TASKS, id)
    }
}

#[cfg(test)]
mod tests;
