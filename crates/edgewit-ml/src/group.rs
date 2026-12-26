//! Groups of models: the versions of one model.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{object, text},
};

/// A group as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    /// The version of the model that was registered last; 0 without one.
    pub latest_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created_time: i64,
    pub last_updated_time: i64,
}

impl Group {
    /// A group without models.
    #[must_use]
    pub fn new(name: String, description: Option<String>, now: i64) -> Self {
        Self {
            name,
            latest_version: 0,
            description,
            created_time: now,
            last_updated_time: now,
        }
    }

    /// The group that `body` describes.
    ///
    /// # Errors
    ///
    /// It has no name.
    pub fn read(body: &Value, now: i64) -> Result<Self, Refusal> {
        let fields = object(body, "model group")?;
        let name = text(fields, "name")?.ok_or_else(|| {
            let reason = "model group name must not be null";
            Refusal::new(500, "null_pointer_exception", reason)
        })?;
        Ok(Self::new(name, text(fields, "description")?, now))
    }

    /// Changes the name and the description to those that `body` has.
    ///
    /// # Errors
    ///
    /// One of them is no text.
    pub fn update(&mut self, body: &Value, now: i64) -> Result<(), Refusal> {
        let fields = object(body, "model group")?;
        if let Some(name) = text(fields, "name")? {
            self.name = name;
        }
        if let Some(description) = text(fields, "description")? {
            self.description = Some(description);
        }
        self.last_updated_time = now;
        Ok(())
    }

    /// The group as the API shows it. All who may read groups may read each of them.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        shown["access"] = json!("public");
        shown
    }
}
