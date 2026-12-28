//! Settings that no index has: how they are written, and OpenSearch's words for a value that they do not take.

use std::{fmt::Display, str::FromStr};

use serde_json::{Map, Value};

use crate::error::IndexError;

/// Adds every leaf of `value` to `out` under its dotted name.
pub fn flatten(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
    match value {
        Value::Object(map) if !map.is_empty() || prefix.is_empty() => {
            for (key, value) in map {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&name, value, out);
            }
        }
        other => {
            out.insert(prefix.to_owned(), other.clone());
        }
    }
}

/// The refusal of a value that is no number.
#[must_use]
pub fn unreadable(name: &str, text: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Failed to parse value [{text}] for setting [{name}]"
    ))
    .with_caused_by(IndexError::number_format(text))
}

/// Refuses a value that is no whole number from `min` to `max`.
///
/// # Errors
///
/// OpenSearch's 400 for the setting `name`.
pub fn whole<T: Copy + FromStr + PartialOrd + Display>(
    name: &str,
    text: &str,
    min: T,
    max: T,
) -> Result<T, IndexError> {
    let number: T = text.parse().map_err(|_| unreadable(name, text))?;
    let limit = if number < min {
        format!(">= {min}")
    } else if number > max {
        format!("<= {max}")
    } else {
        return Ok(number);
    };
    Err(IndexError::illegal_argument(format!(
        "Failed to parse value [{text}] for setting [{name}] must be {limit}"
    )))
}

/// Refuses a value that is neither `true` nor `false`.
///
/// # Errors
///
/// OpenSearch's 400.
pub fn boolean(text: &str) -> Result<bool, IndexError> {
    text.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{text}] as only [true] or [false] are allowed."
        ))
    })
}

#[cfg(test)]
mod tests;
