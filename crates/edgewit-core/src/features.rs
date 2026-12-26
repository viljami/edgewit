//! What a `rank_feature` or `rank_features` field keeps of a number (ADR 0233): the upper half of a `float`, 17 bits, as
//! Lucene's `FeatureField` keeps it in place of how often a word occurs. That is a precision of 0.4 %.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/rank/>

use num_traits::AsPrimitive;
use serde_json::Value;

use crate::{aggs::render::java_double, error::IndexError, java_number, search::sort::score_value};

/// How many bits of a `float` are cut.
const CUT: u32 = 15;

/// The path in the index of the number called `name` in the `rank_features` field `field`. A dot in the name is no step
/// into an object, and a backslash would hide what is after it.
#[must_use]
pub fn path(field: &str, name: &str) -> String {
    let name = name.replace('.', "\u{2}").replace('\\', "\u{3}");
    format!("{field}.{name}")
}

/// The number in `value`, a number or a text, as Java's `floatValue` reads it.
///
/// # Errors
///
/// OpenSearch's `number_format_exception` for a text that is no number.
pub fn read(value: &Value) -> Result<f32, IndexError> {
    match value {
        Value::String(text) => {
            java_number::parse_float(text).ok_or_else(|| java_number::refusal(text))
        }
        _ => Ok(value.as_f64().unwrap_or(f64::NAN).as_()),
    }
}

/// `number` as the index keeps it for the `feature` in `field`; its inverse when less of it is better.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a number that is not above 0, or out of the range of a `float`.
pub fn kept(number: f32, is_inverse: bool, feature: &str, field: &str) -> Result<i64, IndexError> {
    let number = if is_inverse { number.recip() } else { number };
    let refused = |must: &str, end: &str| {
        let got = java_float(number);
        Err(IndexError::illegal_argument(format!(
            "featureValue must be {must}, got: {got} for feature {feature} on field {field}{end}"
        )))
    };
    if !number.is_finite() {
        return refused("finite", "");
    }
    if number < f32::MIN_POSITIVE {
        return refused(
            "a positive normal float",
            " which is less than the minimum positive normal float: 1.1754944E-38",
        );
    }
    Ok(i64::from(number.to_bits() >> CUT))
}

/// The number that the index keeps as `kept`.
#[must_use]
pub fn number(kept: i64) -> f32 {
    let bits = u32::try_from(kept).unwrap_or_default();
    f32::from_bits(bits << CUT)
}

/// `number` as Java's `Float.toString` writes it.
#[must_use]
pub fn java_float(number: f32) -> String {
    match score_value(number).as_f64() {
        Some(exact) => java_double(exact),
        None => java_double(number.into()),
    }
}

#[cfg(test)]
mod tests;
