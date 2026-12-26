//! The tools that there are, with what models are told about them.

use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use edgewit_ml::agent::Tool;

use crate::Params;

/// A kind of tool.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub attributes: Map<String, Value>,
}

impl Entry {
    /// The tool as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "type": self.name,
            "version": self.version,
        })
    }

    /// The tool as the list of all shows it: with what it takes.
    #[must_use]
    pub fn listed(&self) -> Value {
        let mut shown = self.show();
        if !self.attributes.is_empty() {
            shown["attributes"] = self.attributes.clone().into();
        }
        shown
    }
}

static ENTRIES: LazyLock<Vec<Entry>> =
    LazyLock::new(|| serde_json::from_str(include_str!("catalog/tools.json")).unwrap_or_default());

/// Every kind of tool.
#[must_use]
pub fn all() -> &'static [Entry] {
    &ENTRIES
}

/// The kind `name`.
#[must_use]
pub fn find(name: &str) -> Option<&'static Entry> {
    all().iter().find(|entry| entry.name == name)
}

/// What a tool takes when nobody says so. OpenSearch sends its models no schema then, which they refuse.
const ANY_INPUT: &str = r#"{"type":"object","properties":{"input":{"type":"string","description":"The input of the tool"}},"required":["input"]}"#;

/// A tool as a model is told about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub description: String,
    /// Such as `input_schema`, the JSON Schema of what it takes.
    pub attributes: Params,
}

impl Offer {
    /// The `tool` of an agent, which is of the kind `entry`, for a request with `params`.
    #[must_use]
    pub fn new(tool: &Tool, entry: &Entry, params: &Params) -> Self {
        let name = tool.name().to_owned();
        let asked = params.get(&format!("{name}.description"));
        let description = asked.or(tool.description.as_ref());
        let written = |value: &Value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        };
        let mut attributes: Params = [("input_schema".to_owned(), ANY_INPUT.to_owned())].into();
        let known = entry.attributes.iter();
        attributes.extend(known.map(|(name, value)| (name.clone(), written(value))));
        attributes.extend(tool.attributes.clone().unwrap_or_default());
        Self {
            description: description.unwrap_or(&entry.description).clone(),
            name,
            attributes,
        }
    }
}

#[cfg(test)]
mod tests;
