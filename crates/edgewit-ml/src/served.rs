//! The tools that programs outside Edgewit can use over the Model Context Protocol (ADR 0352), as they are kept.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Refusal,
    agent::Tool,
    fields::{Fields, object, text},
};

/// A tool that is served.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Served {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Fields>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<Fields>,
    pub create_time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_update_time: Option<i64>,
}

fn part(fields: &Fields, name: &str) -> Result<Option<Fields>, Refusal> {
    let value = fields.get(name).filter(|value| !value.is_null());
    value.map(|value| object(value, name).cloned()).transpose()
}

/// Puts `change` into `kept`, also into the objects that both have.
fn merge(kept: &mut Fields, change: Fields) {
    for (name, value) in change {
        match (kept.get_mut(&name), value) {
            (Some(Value::Object(kept)), Value::Object(change)) => merge(kept, change),
            (_, value) => {
                kept.insert(name, value);
            }
        }
    }
}

impl Served {
    /// The tool that `body` describes.
    ///
    /// # Errors
    ///
    /// Something is missing or of the wrong kind.
    pub(crate) fn read(body: &Value, now: i64) -> Result<Self, Refusal> {
        let fields = object(body, "tool")?;
        let served = Self {
            kind: text(fields, "type")?.ok_or_else(|| Refusal::bad("type field required"))?,
            name: text(fields, "name")?.unwrap_or_default(),
            description: text(fields, "description")?,
            parameters: part(fields, "parameters")?,
            attributes: part(fields, "attributes")?,
            create_time: now,
            last_update_time: None,
        };
        served.tool()?;
        Ok(served)
    }

    /// The name in `body`, a change of a tool.
    ///
    /// # Errors
    ///
    /// It has none.
    pub(crate) fn named(body: &Value) -> Result<String, Refusal> {
        let name = text(object(body, "tool")?, "name")?;
        name.ok_or_else(|| Refusal::bad("name field required"))
    }

    /// Changes what `body` has. Its type stays.
    ///
    /// # Errors
    ///
    /// Something is of the wrong kind.
    pub(crate) fn update(&mut self, body: &Value, now: i64) -> Result<(), Refusal> {
        let fields = object(body, "tool")?;
        self.description = text(fields, "description")?.or(self.description.take());
        for (kept, name) in [
            (&mut self.parameters, "parameters"),
            (&mut self.attributes, "attributes"),
        ] {
            if let Some(change) = part(fields, name)? {
                merge(kept.get_or_insert_default(), change);
            }
        }
        self.last_update_time = Some(now);
        self.tool().map(drop)
    }

    /// The tool as an agent would have it.
    ///
    /// # Errors
    ///
    /// It wants something that Edgewit does not have.
    pub fn tool(&self) -> Result<Tool, Refusal> {
        Tool::read(&json!({
            "type": self.kind,
            "name": self.name,
            "description": self.description,
            "parameters": self.parameters,
            "attributes": self.attributes,
        }))
    }

    /// The tool as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        json!(self)
    }
}

#[cfg(test)]
mod tests;
