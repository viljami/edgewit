//! The bodies of the actions that take nothing or one whole number (ADR 0152).

use serde_json::{Map, Value};

use super::{ActionKind, invalid, invalid_field};
use crate::error::{ErrorKind, IndexError};

/// An action's one field, a whole number of at least `least`.
pub(super) struct Number {
    name: &'static str,
    /// The plugin's name of the action's body.
    config: &'static str,
    missing: &'static str,
    least: i64,
    /// The refusal of a smaller number.
    small: &'static str,
}

pub(super) const REPLICAS: Number = Number {
    name: "number_of_replicas",
    config: "ReplicaCountActionConfig",
    missing: "number_of_replicas is null",
    least: 0,
    small: "ReplicaCountAction number_of_replicas value must be a non-negative number",
};

pub(super) const PRIORITY: Number = Number {
    name: "priority",
    config: "IndexPriorityActionConfig",
    missing: "priority is null",
    least: 0,
    small: "IndexPriorityAction index_priority value must be a non-negative number",
};

pub(super) const SEGMENTS: Number = Number {
    name: "max_num_segments",
    config: "ForceMergeActionConfig",
    missing: "ForceMergeActionConfig maxNumSegments is null",
    least: 1,
    small: "Force merge {max_num_segments} must be greater than 0",
};

impl Number {
    pub(super) fn parse(&self, body: &Value) -> Result<u32, IndexError> {
        let fields = object(body)?;
        if let Some(key) = fields.keys().find(|key| *key != self.name) {
            return Err(invalid_field(key, self.config));
        }
        let number = whole(fields.get(self.name).ok_or_else(|| invalid(self.missing))?)?;
        if number < self.least {
            return Err(invalid(self.small));
        }
        u32::try_from(number).map_err(|_| IndexError::number_format(&number.to_string()))
    }
}

/// `kind`, whose `body` must be an empty object.
pub(super) fn nothing(body: &Value, kind: ActionKind) -> Result<ActionKind, IndexError> {
    if object(body)?.is_empty() {
        Ok(kind)
    } else {
        Err(unexpected("END_OBJECT", "FIELD_NAME"))
    }
}

fn object(body: &Value) -> Result<&Map<String, Value>, IndexError> {
    let found = match body {
        Value::Object(fields) => return Ok(fields),
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
    };
    Err(unexpected("START_OBJECT", found))
}

fn unexpected(expected: &str, found: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ParsingException,
        format!("Failed to parse object: expecting token of type [{expected}] but found [{found}]"),
    )
}

/// A whole number as OpenSearch reads one: from a string too, and without the fraction of a decimal one.
fn whole(value: &Value) -> Result<i64, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    let whole = match value {
        Value::Number(_) => text.split('.').next().unwrap_or_default(),
        _ => &text,
    };
    whole.parse().map_err(|_| IndexError::number_format(&text))
}
