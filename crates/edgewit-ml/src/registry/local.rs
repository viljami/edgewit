//! Models that run inside Edgewit. Registering and deploying one takes a while, so each is two changes: the first
//! answers with a task, and the second notes what became of it.

use serde_json::{Value, json};

use super::{
    At, Registry,
    tasks::{DEPLOY, REGISTER},
};
use crate::{
    Refusal,
    model::{Registration, Source, State},
};

fn function(source: &Source) -> &'static str {
    match source {
        Source::Content(content) => content.function.name(),
        Source::Trained(trained) => trained.algorithm().name(),
        _ => "REMOTE",
    }
}

impl Registry {
    /// Begins to register the model `wanted`, and gives the id of the task.
    ///
    /// # Errors
    ///
    /// Its id is taken, or its group is not there.
    pub fn accept(&mut self, wanted: &Registration, at: At) -> Result<String, Refusal> {
        self.check_registration(wanted)?;
        self.begin(REGISTER, function(&wanted.source), None, at)
    }

    /// Keeps the model `wanted`, whose content is there, as what the `task` did, and gives its id.
    ///
    /// # Errors
    ///
    /// Its id was taken, or its group removed, in the meantime.
    pub fn registered(
        &mut self,
        task: &str,
        wanted: Registration,
        at: At,
    ) -> Result<String, Refusal> {
        let id = self.add(wanted, false, at)?;
        self.end(task, Some(&id), None, at.now);
        Ok(id)
    }

    /// Begins to deploy the model `id`, and gives the id of the task.
    ///
    /// # Errors
    ///
    /// The model is not there.
    pub fn begin_deploy(&mut self, id: &str, at: At) -> Result<String, Refusal> {
        let function = function(&self.model(id)?.source);
        self.begin(DEPLOY, function, Some(id), at)
    }

    /// Notes that the model `id` is deployed, as what the `task` did.
    ///
    /// # Errors
    ///
    /// The model was removed in the meantime.
    pub fn deployed(&mut self, task: &str, id: &str, at: At) -> Result<(), Refusal> {
        let mut model = self.model(id)?.clone();
        model.deploy(at.node, at.now);
        self.models.put(id, model);
        self.end(task, None, None, at.now);
        Ok(())
    }

    /// Notes that `task` failed, and with it the deployment of its model.
    pub fn failed(&mut self, task: &str, reason: &str, at: At) {
        let deployed = self
            .task(task)
            .ok()
            .filter(|task| task.task_type == DEPLOY)
            .and_then(|task| task.model_id.clone());
        // OpenSearch names the node that each failed on.
        let error = match &deployed {
            Some(_) => json!({at.node: reason}).to_string(),
            None => reason.to_owned(),
        };
        self.end(task, None, Some(error), at.now);
        let Some(id) = deployed else {
            return;
        };
        if let Some(mut model) = self.models.get(&id).cloned() {
            model.model_state = State::DeployFailed;
            model.nodes.clear();
            model.last_updated_time = at.now;
            self.models.put(&id, model);
        }
    }
}

/// What the API answers when a task has begun.
#[must_use]
pub fn begun(task: &str, is_deployment: bool) -> Value {
    if is_deployment {
        json!({"task_id": task, "task_type": DEPLOY, "status": "CREATED"})
    } else {
        json!({"task_id": task, "status": "CREATED"})
    }
}

#[cfg(test)]
mod tests;
