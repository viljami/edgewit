//! The document that a rule is held against.

use std::collections::HashMap;

use serde_json::Value;

/// The source of a document, and the aliases of the fields in its index.
#[derive(Debug, Clone, Copy)]
pub struct Document<'a> {
    pub source: &'a Value,
    /// The names of the fields behind aliases.
    pub aliases: &'a HashMap<String, String>,
}

impl<'a> Document<'a> {
    /// The values of the field `path`, or of the one that it is an alias of. `null` is no value.
    #[must_use]
    pub fn values(&self, path: &str) -> Vec<&'a Value> {
        let path = self.aliases.get(path).map_or(path, String::as_str);
        let mut values = Vec::new();
        find(self.source, path, &mut values);
        values
    }

    /// The values of all fields.
    #[must_use]
    pub fn all(&self) -> Vec<&'a Value> {
        let mut values = Vec::new();
        leaves(self.source, &mut values);
        values
    }
}

/// Collects the values at `path` in `value`. A dot in a name is the same as an object in an object.
fn find<'a>(value: &'a Value, path: &str, found: &mut Vec<&'a Value>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| find(value, path, found)),
        Value::Object(fields) => {
            if let Some(value) = fields.get(path) {
                values_of(value, found);
            }
            for (dot, _) in path.match_indices('.') {
                if let Some(inner) = fields.get(&path[..dot]) {
                    find(inner, &path[dot + 1..], found);
                }
            }
        }
        _ => {}
    }
}

/// Collects the values of a field: a list has many.
fn values_of<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| values_of(value, found)),
        Value::Object(_) | Value::Null => {}
        value => found.push(value),
    }
}

fn leaves<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| leaves(value, found)),
        Value::Object(fields) => fields.values().for_each(|value| leaves(value, found)),
        Value::Null => {}
        value => found.push(value),
    }
}

#[cfg(test)]
mod tests;
