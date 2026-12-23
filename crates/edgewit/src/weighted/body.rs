//! The bodies of the requests that change the weights, refused as OpenSearch refuses them.

use std::collections::BTreeMap;

use edgewit_core::{
    error::{ErrorKind, IndexError},
    java_number,
};
use serde_json::{Map, Value};

/// The version of a `DELETE` that names none, which is never the current one.
const UNNAMED: i64 = -2;

/// `{"weights": {"<value>": "<weight>", …}, "_version": <n>}` for `attribute`: the weights and the version they replace.
///
/// # Errors
///
/// A 400 for another body, no weights or version, or weights of 0 for more than half of the values.
pub fn put(attribute: &str, body: &[u8]) -> Result<(BTreeMap<String, f64>, i64), IndexError> {
    let mut weights = BTreeMap::new();
    let mut version = None;
    for (key, value) in object(body)? {
        match (key.as_str(), value) {
            ("weights", Value::Object(values)) => {
                for (name, weight) in values {
                    weights.insert(name, number(&weight)?);
                }
            }
            ("weights", _) => {
                return Err(IndexError::parse(
                    "failed to parse weighted routing request object  [weights], expected object",
                ));
            }
            ("_version", Value::Number(number)) => version = whole(&number),
            ("_version", _) => {
                return Err(IndexError::parse(format!(
                    "failed to parse weighted routing request [{attribute}], unknown type"
                )));
            }
            (key, _) => {
                return Err(IndexError::parse(format!(
                    "failed to parse weighted routing request object [{key}]"
                )));
            }
        }
    }
    let mut failures = Vec::new();
    if weights.is_empty() {
        failures.push("Weights are missing".to_owned());
    }
    if version.is_none() {
        failures.push("Version is missing".to_owned());
    }
    if failures.is_empty() {
        failures.extend(too_many_zeros(&weights));
    }
    match version.filter(|_| failures.is_empty()) {
        Some(version) => Ok((weights, version)),
        None => Err(IndexError::validations(&failures)),
    }
}

/// `{"_version": <n>}`: the version of the weights to delete.
///
/// # Errors
///
/// A 400 for another body.
pub fn delete(body: &[u8]) -> Result<i64, IndexError> {
    if body.is_empty() {
        return Ok(UNNAMED);
    }
    let mut version = None;
    for (key, value) in object(body)? {
        version = match (key.as_str(), value) {
            ("_version", Value::Number(number)) => whole(&number),
            ("_version", Value::String(text)) => {
                let number = java_number::parse_long(&text);
                Some(number.ok_or_else(|| IndexError::number_format(&text))?)
            }
            _ => {
                return Err(IndexError::parse(format!(
                    "failed to parse delete weighted routing request body [{key}], unknown type"
                )));
            }
        };
    }
    Ok(version.unwrap_or(UNNAMED))
}

/// The members of a body, which must have one.
fn object(body: &[u8]) -> Result<Map<String, Value>, IndexError> {
    let empty = || IndexError::parse("Empty request body");
    if body.is_empty() {
        return Err(empty());
    }
    let body = serde_json::from_slice(body).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    match body {
        Value::Object(members) if !members.is_empty() => Ok(members),
        _ => Err(empty()),
    }
}

/// A version, without the fraction Java drops.
fn whole(number: &serde_json::Number) -> Option<i64> {
    let whole = number.to_string();
    whole.split('.').next()?.parse().ok()
}

/// A weight, which OpenSearch takes only as a string.
fn number(weight: &Value) -> Result<f64, IndexError> {
    let Value::String(text) = weight else {
        return Err(IndexError::parse(
            "failed to parse weighted routing request attribute [null], unknown type",
        ));
    };
    let number = java_number::parse_double(text).filter(|number| number.is_finite());
    number.ok_or_else(|| IndexError::number_format(text))
}

/// The refusal of weights that leave less than half of the values to search.
fn too_many_zeros(weights: &BTreeMap<String, f64>) -> Option<String> {
    let zeros = weights.values().filter(|weight| **weight == 0.0).count();
    let most = weights.len() / 2;
    let shown: Vec<String> = weights
        .iter()
        .map(|(value, weight)| format!("{value}={weight:?}"))
        .collect();
    (zeros > most).then(|| {
        format!(
            "There are too many attribute values [{{{}}}] given zero weight [{zeros}]. Maximum expected number of routing weights having zero weight is [{most}]",
            shown.join(", ")
        )
    })
}

#[cfg(test)]
mod tests;
