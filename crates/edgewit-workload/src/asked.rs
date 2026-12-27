//! The body of a request that makes or changes a group.

use edgewit_core::{
    error::{ErrorKind, IndexError},
    setting::flatten,
};
use serde_json::{Map, Value};

use crate::{
    group::Mode,
    limits::{self, Limits},
    search_settings,
};

/// Changes of dotted names: a value as text, or nothing to remove it. None at all removes everything.
type Changes = Vec<(String, Option<String>)>;

/// What a request says; `None` for what it does not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asked {
    pub name: Option<String>,
    pub mode: Option<Mode>,
    pub limits: Option<Limits>,
    pub settings: Option<Changes>,
    pub throttling: Option<Changes>,
}

impl Asked {
    /// Reads `body`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for a key that groups do not have, and for a value that it does not take.
    pub fn read(body: &Value) -> Result<Self, IndexError> {
        let refused = |reason: String| Err(IndexError::illegal_argument(reason));
        let Some(fields) = body.as_object() else {
            return refused("Expected START_OBJECT token but found [null]".to_owned());
        };
        let mut asked = Self::default();
        for (key, value) in fields {
            match (key.as_str(), value) {
                ("settings", _) => {
                    let changes = changes(value)?;
                    for (name, text) in &changes {
                        search_settings::check(name, text.as_deref())?;
                    }
                    asked.settings = Some(changes);
                }
                ("throttling", _) => asked.throttling = Some(changes(value)?),
                // Edgewit gives a group its id and its time.
                (_, Value::Null) | ("_id" | "updated_at", _) => {}
                ("name", _) => asked.name = Some(text(value)),
                ("resiliency_mode", _) => asked.mode = Some(Mode::named(&text(value))?),
                ("resource_limits", _) => asked.limits = Some(limits::read(value)?),
                (_, Value::Object(_)) => {
                    return refused(format!("{key} is not a valid object in WorkloadGroup"));
                }
                _ => return refused(format!("{key} is not a valid field in WorkloadGroup")),
            }
        }
        Ok(asked)
    }
}

/// `value` as Java reads a text.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The settings in `value`, an object or `null`.
fn changes(value: &Value) -> Result<Changes, IndexError> {
    let found = match value {
        Value::Null => return Ok(Changes::new()),
        Value::Object(_) => {
            let mut flat = Map::new();
            flatten("", value, &mut flat);
            let flat = flat.into_iter();
            return Ok(flat
                .map(|(name, value)| (name, (!value.is_null()).then(|| text(&value))))
                .collect());
        }
        Value::String(_) => "VALUE_STRING",
        Value::Number(_) => "VALUE_NUMBER",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Array(_) => "START_ARRAY",
    };
    let reason = format!(
        "Failed to parse object: expecting token of type [START_OBJECT] but found [{found}]"
    );
    Err(IndexError::of(ErrorKind::ParsingException, reason))
}

#[cfg(test)]
mod tests;
