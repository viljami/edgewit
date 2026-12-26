//! The texts of a document that the processors for models work on, as their option `field_map` names them: the fields with
//! texts, in objects and lists of objects too, and the field that gets what is made of each.

use serde_json::{Map, Value};

use crate::{error::IndexError, ingest::java};

/// A `field_map`, or a part of one: what is done with each field.
pub type Fields = Vec<(String, Node)>;

/// What is done with a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// What is made of its texts goes to the field with this name beside it.
    Into(String),
    /// It is an object, or a list of them, with these fields.
    Within(Fields),
}

/// Reads `map`, a `field_map`.
#[must_use]
pub fn fields(map: &Map<String, Value>) -> Fields {
    let node = |value: &Value| match value {
        Value::Object(map) => Node::Within(fields(map)),
        other => Node::Into(java::to_string(other)),
    };
    map.iter()
        .map(|(name, value)| (name.clone(), node(value)))
        .collect()
}

/// Checks that `map` has texts, or nothing, where `fields` say.
///
/// # Errors
///
/// OpenSearch's error for the first value that is something else.
pub fn check(map: &Map<String, Value>, fields: &Fields) -> Result<(), IndexError> {
    let refused = |name: &str, what: &str| {
        IndexError::illegal_argument(format!("{what}, cannot process it").replace("{}", name))
    };
    let mismatch = |name: &str| {
        IndexError::illegal_argument(format!(
            "[{name}] configuration doesn't match actual value type, configuration type is: java.lang.String, actual \
             value type is: java.util.HashMap"
        ))
    };
    for (name, node) in fields {
        let within = |map: &Map<String, Value>| match node {
            Node::Within(fields) => check(map, fields),
            Node::Into(_) => Err(mismatch(name)),
        };
        match map.get(name) {
            None | Some(Value::Null | Value::String(_)) => {}
            Some(Value::Object(map)) => within(map)?,
            Some(Value::Array(items)) => {
                for item in items {
                    match item {
                        Value::String(_) => {}
                        Value::Object(map) => within(map)?,
                        Value::Null => return Err(refused(name, "list type field [{}] has null")),
                        Value::Array(_) => {
                            return Err(refused(name, "list type field [{}] is nested list type"));
                        }
                        _ => {
                            return Err(refused(name, "list type field [{}] has non string value"));
                        }
                    }
                }
            }
            Some(_) => {
                return Err(refused(
                    name,
                    "map type field [{}] is neither string nor nested type",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
