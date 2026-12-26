//! How much each query of a `hybrid` counts.

use serde_json::Value;

use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::describe::java_float,
};

pub(super) const NO_NUMBERS: &str = "must be a collection of numbers";

/// How far the weights may be from 1 together: 0.01 as an `f32`.
const DELTA: f64 = 0.009_999_999_776_482_582;

/// The `weights` of a query that has `queries`.
pub(super) fn of_request(items: &[Node], queries: usize) -> Result<Vec<f32>, IndexError> {
    let numbers = items.iter().map(|item| match &item.kind {
        Kind::Number(_) => float(&item.to_value()),
        _ => None,
    });
    let refused = |why: &str| IndexError::illegal_argument(mistaken(why));
    let numbers: Vec<f32> = numbers
        .collect::<Option<_>>()
        .ok_or_else(|| refused(NO_NUMBERS))?;
    if numbers.is_empty() {
        return Err(refused(
            "must not be empty: omit it to weight every sub-query equally",
        ));
    }
    if numbers.len() != queries {
        return Err(refused(&format!(
            "number of weights [{}] must match number of sub-queries [{queries}]",
            numbers.len()
        )));
    }
    checked(numbers)
}

/// The `weights` in the parameters of a processor.
pub(super) fn of_processor(given: &Value) -> Result<Vec<f32>, IndexError> {
    let numbers = given
        .as_array()
        .and_then(|items| items.iter().map(float).collect::<Option<_>>());
    let refused = || IndexError::illegal_argument(format!("parameter [weights] {NO_NUMBERS}"));
    checked(numbers.ok_or_else(refused)?)
}

/// OpenSearch's error for the `weights` of a query.
pub(super) fn mistaken(why: &str) -> String {
    format!("[hybrid] query [weights] {why}")
}

fn float(value: &Value) -> Option<f32> {
    value.as_f64()?.to_string().parse().ok()
}

/// `weights`, each from 0 to 1 and 1 together.
fn checked(weights: Vec<f32>) -> Result<Vec<f32>, IndexError> {
    let refused = |what: &str| {
        let shown: Vec<String> = weights.iter().map(|weight| java_float(*weight)).collect();
        let shown = shown.join(", ");
        IndexError::illegal_argument(format!("{what}, submitted weights: [{shown}]"))
    };
    if weights.iter().any(|weight| !(0.0..=1.0).contains(weight)) {
        return Err(refused("all weights must be in range [0.0 ... 1.0]"));
    }
    let sum: f32 = weights.iter().fold(0.0, |sum, weight| sum + weight);
    if (1.0 - f64::from(sum)).abs() > DELTA {
        return Err(refused(
            "sum of weights for combination must be equal to 1.0",
        ));
    }
    Ok(weights)
}
