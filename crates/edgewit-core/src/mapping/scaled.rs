//! The `scaling_factor` of a `scaled_float` field.

use serde_json::Value;

use crate::{aggs::render::java_double, decimal::Factor, error::IndexError, java_number};

/// Reads the `scaling_factor` of the field `name`.
///
/// # Errors
///
/// OpenSearch's error for one that is no number above 0.
pub(super) fn factor(name: &str, value: &Value) -> Result<Factor, IndexError> {
    let text = match value {
        Value::Null => {
            return Err(IndexError::mapper_parsing(format!(
                "[scaling_factor] on mapper [{name}] of type [scaled_float] must not have a [null] value"
            )));
        }
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let number =
        java_number::parse_double(&text).ok_or_else(|| IndexError::number_format(&text))?;
    Factor::new(number).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "[scaling_factor] must be a positive number, got [{}]",
            java_double(number)
        ))
    })
}
