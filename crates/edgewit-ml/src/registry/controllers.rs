//! The controllers of the models (ADR 0373), and whom they let through.

use serde_json::{Value, json};

use super::Registry;
use crate::{Refusal, controller::Controller, limit::Limit, model::Model};

/// The index that OpenSearch keeps them in, which its answers name.
pub const CONTROLLERS: &str = ".plugins-ml-controller";

fn missing(reason: &str) -> Refusal {
    Refusal::status(404, reason)
}

impl Registry {
    /// The model `id`, which can have a controller.
    fn controlled(&self, id: &str) -> Result<Model, Refusal> {
        let model = self.models.get(id).ok_or_else(|| {
            missing(
                "Failed to find model to create the corresponding model controller with the provided model ID",
            )
        })?;
        match model.algorithm() {
            "REMOTE" | "TEXT_EMBEDDING" => Ok(model.clone()),
            other => Err(Refusal::status(
                403,
                format!(
                    "Creating model controller on this operation on the function category {other} is not supported."
                ),
            )),
        }
    }

    fn mark(&mut self, id: &str, has_controller: bool) {
        if let Some(mut model) = self.models.get(id).cloned() {
            model.is_controller_enabled = Some(has_controller);
            self.models.put(id, model);
        }
    }

    /// Gives the model `id` the controller that `body` describes, in place of any that it has.
    ///
    /// # Errors
    ///
    /// The model is not there or cannot have one, or a limit cannot be used.
    pub fn create_controller(&mut self, id: &str, body: &Value) -> Result<Value, Refusal> {
        let controller = Controller::read(body)?;
        self.controlled(id)?;
        let (version, _) = self.controllers.put(id, controller);
        let is_new = version == 1;
        if is_new {
            self.mark(id, true);
        }
        let status = if is_new { "CREATED" } else { "UPDATED" };
        Ok(json!({"model_id": id, "status": status}))
    }

    /// The controller of the model `id`.
    ///
    /// # Errors
    ///
    /// It has none.
    pub fn controller(&self, id: &str) -> Result<&Controller, Refusal> {
        self.controllers.get(id).ok_or_else(|| {
            missing(if self.controllers.is_unused() {
                "Failed to find model controller"
            } else {
                "Failed to find model controller with the provided model ID"
            })
        })
    }

    /// Changes the limits that `body` names in the controller of the model `id`.
    ///
    /// # Errors
    ///
    /// The model is not there or has no controller, or a limit cannot be used.
    pub fn update_controller(&mut self, id: &str, body: &Value) -> Result<Value, Refusal> {
        let changes = Controller::read(body)?;
        self.controlled(id)?;
        let Some(mut controller) = self.controllers.get(id).cloned() else {
            return Err(Refusal::status(
                409,
                format!(
                    "Model controller haven't been created for the model. Consider calling create model controller \
                     api instead. Model ID: {id}"
                ),
            ));
        };
        controller.update(changes);
        Ok(self.controllers.update(CONTROLLERS, id, controller))
    }

    /// Removes the controller of the model `id`.
    ///
    /// # Errors
    ///
    /// It has none.
    pub fn delete_controller(&mut self, id: &str) -> Result<Value, Refusal> {
        if self.controllers.get(id).is_none() {
            return Err(missing("Failed to find model controller"));
        }
        self.mark(id, false);
        Ok(self.controllers.remove(CONTROLLERS, id))
    }

    /// The limits on the calls of the model `id` by `user`: that of everybody, and that of the user.
    #[must_use]
    pub fn limits(&self, id: &str, user: Option<&str>) -> (Option<&Limit>, Option<&Limit>) {
        let model = self.models.get(id);
        let of_users = self.controllers.get(id);
        (
            model.and_then(|model| model.rate_limiter.as_ref()),
            of_users.and_then(|controller| controller.user_rate_limiter.get(user?)),
        )
    }
}

#[cfg(test)]
mod tests;
