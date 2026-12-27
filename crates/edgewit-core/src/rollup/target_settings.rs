//! The `target_index_settings` of a rollup job: what its target is created with.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{
    error::IndexError, json_tree::Node, search::given::object, settings::IndexSettings, suggest,
};

/// The settings by their dotted names, each a text, a list of texts or `null`.
pub type Settings = BTreeMap<String, Value>;

pub(super) fn read(node: &Node) -> Result<Settings, IndexError> {
    object(node)?;
    let mut settings = Settings::new();
    flatten("", &node.to_value(), &mut settings);
    Ok(settings)
}

fn flatten(path: &str, value: &Value, out: &mut Settings) {
    let text = |value: &Value| match value {
        Value::String(text) => Value::String(text.clone()),
        Value::Null => Value::Null,
        other => Value::String(other.to_string()),
    };
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                let path = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                flatten(&path, value, out);
            }
        }
        Value::Array(items) => {
            out.insert(path.to_owned(), items.iter().map(text).collect());
        }
        other => {
            out.insert(path.to_owned(), text(other));
        }
    }
}

/// Refuses settings that no index can have. Unlike in the body of a new index, each needs its `index.`.
///
/// # Errors
///
/// Those of [`IndexSettings::parse`].
pub(super) fn check(settings: &Settings) -> Result<(), IndexError> {
    let mut names = settings.keys();
    if let Some(bare) = names.find(|name| !name.starts_with("index.")) {
        return Err(suggest::unknown_setting(bare));
    }
    IndexSettings::parse(&settings.clone().into_iter().collect()).map(drop)
}

/// The settings as objects in objects, as OpenSearch shows them.
pub(super) fn render(settings: &Settings) -> Value {
    let mut shown = Map::new();
    for (path, value) in settings {
        let mut at = &mut shown;
        let mut parts = path.split('.').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                at.insert(part.to_owned(), value.clone());
                break;
            }
            let inner = at.entry(part).or_insert_with(|| Value::Object(Map::new()));
            let Value::Object(inner) = inner else {
                break;
            };
            at = inner;
        }
    }
    Value::Object(shown)
}

#[cfg(test)]
mod tests;
