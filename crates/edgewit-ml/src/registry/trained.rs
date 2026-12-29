//! Models that learned from rows, and the tasks that train them beside the requests.

use edgewit_learn::algorithm::{Algorithm, Trained};

use super::{At, Registry, check_room, id_for, tasks::TRAINING};
use crate::{Refusal, model::Model};

/// Why the model `id` cannot be asked about texts.
pub(super) fn rows_only(id: &str) -> Refusal {
    Refusal::bad(format!(
        "The model [{id}] answers rows of numbers only: call it with [input_data] or [input_query]"
    ))
}

/// Refuses to deploy a model that needs no deployment.
pub(super) fn check_deploy(id: &str, model: &Model) -> Result<(), Refusal> {
    if model.learned().is_none() {
        return Ok(());
    }
    Err(Refusal::bad(format!(
        "The model [{id}] learned from rows: it is called without being deployed"
    )))
}

impl Registry {
    /// Keeps what was `learned` as a model, and gives its id.
    ///
    /// # Errors
    ///
    /// There are too many models.
    pub fn learn(&mut self, learned: Trained, at: At) -> Result<String, Refusal> {
        check_room(&self.models, "models")?;
        let id = id_for("model", None, &self.models, at.new_id)?;
        self.models.put(&id, Model::trained(learned, at.now));
        Ok(id)
    }

    /// Begins to train `algorithm` with rows from `input`, and gives the id of the task.
    ///
    /// # Errors
    ///
    /// No id can be made.
    pub fn begin_training(
        &mut self,
        algorithm: Algorithm,
        input: &str,
        at: At,
    ) -> Result<String, Refusal> {
        let id = self.begin(TRAINING, algorithm.name(), None, at)?;
        if let Some(mut task) = self.tasks.get(&id).cloned() {
            task.input_type = Some(input.to_owned());
            self.tasks.put(&id, task);
        }
        Ok(id)
    }

    /// Keeps what was `learned` as what the `task` did.
    ///
    /// # Errors
    ///
    /// There are too many models.
    pub fn end_training(&mut self, task: &str, learned: Trained, at: At) -> Result<(), Refusal> {
        let id = self.learn(learned, at)?;
        self.end(task, Some(&id), None, at.now);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
