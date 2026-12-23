//! The numbers of a JSON value or its text, as OpenSearch reads them.

use serde_json::Value;

use super::Indexed;
use crate::java_number;

/// An integer field's value, without its fraction, when it is from `min` to `max`.
pub(super) fn integer(value: &Value, min: i64, max: i64) -> Option<Indexed> {
    let whole = match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().and_then(truncate)),
        Value::String(text) => text
            .parse::<i64>()
            .ok()
            .or_else(|| java_number::parse_double(text).and_then(truncate)),
        _ => None,
    }?;
    (min..=max).contains(&whole).then_some(Indexed::Long(whole))
}

/// The whole part of `value` when an `i64` holds it.
fn truncate(value: f64) -> Option<i64> {
    let whole = value.trunc();
    if whole.is_finite() {
        format!("{whole:.0}").parse().ok()
    } else {
        None
    }
}

/// A `float` field's value: the decimal text read straight to `f32`, as OpenSearch's parser does.
pub(super) fn single(value: &Value) -> Option<f32> {
    let number = match value {
        Value::Number(number) => number.to_string().parse().ok(),
        Value::String(text) => java_number::parse_float(text),
        _ => None,
    };
    number.filter(|number: &f32| number.is_finite())
}

/// A `double` field's value.
pub(super) fn float(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => java_number::parse_double(text),
        _ => None,
    }?;
    number.is_finite().then_some(number)
}
