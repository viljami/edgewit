//! The `_routing` metadata mapping (ADR 0097): `{"required": true}` makes every write and single-document read of
//! the index name a custom `routing`. <https://docs.opensearch.org/3.10/field-types/metadata-fields/routing/>

use serde_json::{Map, Value, json};

use crate::error::IndexError;

/// Parses the `_routing` object of a mapping body: whether routing is required.
///
/// # Errors
///
/// OpenSearch's errors for a value that is not an object, an unknown parameter or a `required` that is not a
/// boolean.
pub fn parse(value: &Value) -> Result<bool, IndexError> {
    let Value::Object(params) = value else {
        // OpenSearch's message names `_parent`, a metadata field it no longer has.
        return Err(IndexError::illegal_argument(
            "[_parent] must be an object containing [type]",
        ));
    };
    let mut required = false;
    for (param, value) in params {
        if param != "required" {
            return Err(IndexError::mapper_parsing(format!(
                "unknown parameter [{param}] on mapper [_routing] of type [null]"
            )));
        }
        required = flag(value)?;
    }
    Ok(required)
}

/// A boolean of a metadata field.
///
/// # Errors
///
/// `illegal_argument_exception` for anything but `true` and `false`, which may be texts.
pub(crate) fn flag(value: &Value) -> Result<bool, IndexError> {
    let shown = match value {
        Value::Bool(flag) => return Ok(*flag),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    shown.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{shown}] as only [true] or [false] are allowed."
        ))
    })
}

/// Adds `_routing` to a rendered mapping when routing is required: OpenSearch leaves out the default, `false`.
pub fn render(required: bool, out: &mut Map<String, Value>) {
    if required {
        out.insert("_routing".to_owned(), json!({"required": true}));
    }
}

/// Checks a mapping update against the index's `required`: OpenSearch refuses any change of it.
///
/// # Errors
///
/// `illegal_argument_exception` with OpenSearch's message when `update` changes `required`.
pub fn merge(current: bool, update: Option<bool>) -> Result<(), IndexError> {
    match update {
        Some(update) if update != current => Err(IndexError::illegal_argument(format!(
            "Mapper for [_routing] conflicts with existing mapper:\n\tCannot update parameter [required] from \
             [{current}] to [{update}]"
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
