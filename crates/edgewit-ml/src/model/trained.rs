//! Models that an algorithm of ML Commons learned from rows. They have no group and no version of their own, are never
//! deployed, and answer rows of numbers.

use edgewit_learn::algorithm::Trained;
use serde_json::{Value, json};

use super::{Model, Source, State};
use crate::Refusal;

impl Model {
    /// The model with what was `learned`.
    #[must_use]
    pub fn trained(learned: Trained, now: i64) -> Self {
        Self {
            name: learned.algorithm().name().to_owned(),
            model_group_id: String::new(),
            model_version: 1,
            description: None,
            model_state: State::Trained,
            model_config: None,
            auto_deploy: None,
            is_enabled: None,
            rate_limiter: None,
            is_controller_enabled: None,
            created_time: now,
            last_updated_time: now,
            last_deployed_time: None,
            nodes: Vec::new(),
            source: Source::Trained(Box::new(learned)),
        }
    }

    /// What it learned, if it is such a model.
    #[must_use]
    pub fn learned(&self) -> Option<&Trained> {
        match &self.source {
            Source::Trained(learned) => Some(learned),
            _ => None,
        }
    }

    /// Refuses to change a model that was trained.
    pub(super) fn check_update(&self) -> Result<(), Refusal> {
        if self.learned().is_none() {
            return Ok(());
        }
        Err(Refusal::status(
            403,
            format!(
                "The function category {} is not supported at this time.",
                self.algorithm()
            ),
        ))
    }

    pub(super) fn show_trained(&self) -> Value {
        json!({
            "name": self.name,
            "algorithm": self.algorithm(),
            "model_version": "1.0.0",
            "model_state": self.model_state,
            "is_hidden": false,
        })
    }
}
