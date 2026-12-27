//! Fields with dots in their names as the objects they stand for: `{"a.b": 1}` is `{"a": {"b": 1}}`. The processors for
//! models read documents like that.

use serde_json::{Map, Value};

use super::java;
use crate::error::IndexError;

/// The most objects that one name may stand for.
const MAX_DEPTH: usize = 100;

/// Whether [`map`] changes `map`, or refuses it.
pub fn has_dots(map: &Map<String, Value>) -> bool {
    fn within(value: &Value) -> bool {
        match value {
            Value::Object(map) => has_dots(map),
            Value::Array(items) => items.iter().any(within),
            _ => false,
        }
    }
    map.iter()
        .any(|(name, value)| name.contains('.') || name.trim().is_empty() || within(value))
}

/// `map` without dots in its names, nor in those of the objects and lists in it.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a name that is empty, or that is between dots, and an error for a field
/// that is a value and an object at once.
pub fn map(map: Map<String, Value>) -> Result<Map<String, Value>, IndexError> {
    let mut made = Map::new();
    for (name, value) in map {
        let value = self::value(value)?;
        put(&mut made, &name, value)?;
    }
    Ok(made)
}

fn value(value: Value) -> Result<Value, IndexError> {
    Ok(match value {
        Value::Object(fields) => Value::Object(map(fields)?),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(self::value)
                .collect::<Result<_, _>>()?,
        ),
        other => other,
    })
}

/// Puts `value` at `path`, a name that may have dots. An object is joined with one that is there.
///
/// # Errors
///
/// Those of [`map`].
pub fn put(map: &mut Map<String, Value>, path: &str, value: Value) -> Result<(), IndexError> {
    if path.trim().is_empty() {
        return Err(IndexError::illegal_argument(
            "Field name cannot be null or empty",
        ));
    }
    let parts: Vec<&str> = path.split('.').collect();
    if parts.iter().any(|part| part.trim().is_empty()) {
        return Err(IndexError::illegal_argument(format!(
            "Field name '{path}' contains invalid dot usage"
        )));
    }
    if parts.len() > MAX_DEPTH {
        return Err(IndexError::illegal_argument(format!(
            "a field name with more than {MAX_DEPTH} parts cannot be processed"
        )));
    }
    let mut at = map;
    for part in &parts[..parts.len() - 1] {
        let next = at
            .entry((*part).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let found = java::type_name(next);
        at = next.as_object_mut().ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "field [{part}] of [{path}] is of type [{found}], not an object"
            ))
        })?;
    }
    let last = parts[parts.len() - 1];
    match (at.get_mut(last), value) {
        (Some(Value::Object(there)), Value::Object(more)) => {
            for (name, value) in more {
                put(there, &name, value)?;
            }
        }
        (_, value) => {
            at.insert(last.to_owned(), value);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
