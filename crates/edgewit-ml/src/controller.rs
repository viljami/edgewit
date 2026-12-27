//! The controller of a model: how often each user may call it (ADR 0373).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Refusal, fields::object, limit::Limit};

/// A controller as it is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Controller {
    /// The limits by the names of the users. Who is not here has none.
    #[serde(default)]
    pub user_rate_limiter: BTreeMap<String, Limit>,
}

impl Controller {
    /// The controller that `body` describes.
    ///
    /// # Errors
    ///
    /// One of its limits cannot be used.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let users = object(body, "controller")?.get("user_rate_limiter");
        let Some(users) = users.filter(|users| !users.is_null()) else {
            return Ok(Self::default());
        };
        let mut read = BTreeMap::new();
        for (user, limit) in object(users, "user_rate_limiter")? {
            let limit = Limit::read(limit)?;
            if !limit.is_empty() {
                read.insert(user.clone(), limit);
            }
        }
        Ok(Self {
            user_rate_limiter: read,
        })
    }

    /// Changes the users that `changes` name, and keeps the others.
    pub fn update(&mut self, changes: Self) {
        for (user, limit) in changes.user_rate_limiter {
            self.user_rate_limiter
                .entry(user)
                .or_default()
                .update(limit);
        }
    }

    /// The controller of the model `id` as the API shows it.
    #[must_use]
    pub fn show(&self, id: &str) -> Value {
        json!({"model_id": id, "user_rate_limiter": self.user_rate_limiter})
    }
}

#[cfg(test)]
mod tests;
