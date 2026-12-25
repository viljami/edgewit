//! The `after` of a `composite`: each value as its source reads it, so that it stands among the keys of the buckets.

use num_traits::AsPrimitive;
use serde_json::{Number, Value};

use super::SourceSpec;
use crate::{
    aggs::{request::AggKind, values::Typed, zone::Zone},
    date_math,
    error::{ErrorKind, IndexError},
    geo::cell::Grid,
    java_number,
    mapping::java_class,
    search::sort::{text_of, unsigned_key},
};

/// `value` as the source `spec`, on values of the type `typed`, compares it to its keys.
///
/// # Errors
///
/// OpenSearch's shard errors for a value that the source cannot read.
pub fn read(spec: &SourceSpec, typed: &Typed, value: &Value) -> Result<Value, IndexError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    match &spec.kind {
        AggKind::DateHistogram { zone, .. } => match &spec.source.format {
            Some(format) => date(&text_of(value), typed, format, zone),
            None => long(value),
        },
        AggKind::Histogram { .. } => double(value),
        AggKind::Grid(_) if value.is_number() => long(value),
        AggKind::Grid(_) => tile(&text_of(value)),
        _ => match typed {
            Typed::Bool => match text_of(value).as_str() {
                "true" => Ok(true.into()),
                "false" => Ok(false.into()),
                text => Err(IndexError::illegal_argument(format!(
                    "Cannot parse boolean [{text}], expected either [true] or [false]"
                ))),
            },
            Typed::Integer | Typed::Date(_) => long(value),
            Typed::Unsigned => {
                unsigned_key(value, ErrorKind::IllegalArgumentException).map(Value::from)
            }
            Typed::Double | Typed::Float => double(value),
            _ => word(value, *typed == Typed::Ip),
        },
    }
}

fn date(text: &str, typed: &Typed, format: &str, zone: &Zone) -> Result<Value, IndexError> {
    let format = match typed {
        Typed::Date(format) => format,
        _ => format,
    };
    if text.is_empty() {
        return Err(IndexError::parse("cannot parse empty date"));
    }
    if text.starts_with("now") {
        return Err(IndexError::parse("could not read the current timestamp"));
    }
    date_math::resolve(text, format, 0, false, zone).map(Value::from)
}

/// The number of the tile `text`.
fn tile(text: &str) -> Result<Value, IndexError> {
    Grid::tile(text).map(Value::from).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "Invalid geotile_grid hash string of {text}. Must be three integers in a form \"zoom/x/y\"."
        ))
    })
}

/// Java's `Long.parseLong`, or the whole number below what `Double.parseDouble` reads.
fn long(value: &Value) -> Result<Value, IndexError> {
    let text = text_of(value);
    let whole = java_number::parse_long(&text).or_else(|| {
        let number = java_number::parse_double(&text)?;
        Some(number.floor().as_())
    });
    whole
        .map(Value::from)
        .ok_or_else(|| java_number::refusal(&text))
}

fn double(value: &Value) -> Result<Value, IndexError> {
    if value.is_number() {
        return Ok(value.clone());
    }
    let text = text_of(value);
    let number = java_number::parse_double(&text).ok_or_else(|| java_number::refusal(&text))?;
    // JSON has no number for these: `NaN` is after every other in Java.
    let finite = if number.is_nan() {
        f64::MAX
    } else {
        number.clamp(f64::MIN, f64::MAX)
    };
    Ok(Number::from_f64(finite).into())
}

/// A text, or the bytes of an address.
fn word(value: &Value, is_ip: bool) -> Result<Value, IndexError> {
    let Value::String(text) = value else {
        let class = java_class(value);
        return Err(IndexError::illegal_argument(format!(
            "invalid value, expected string, got {class}"
        )));
    };
    if !is_ip {
        return Ok(value.clone());
    }
    crate::ip::encode(text).map(Value::String).ok_or_else(|| {
        IndexError::illegal_argument(format!("'{text}' is not an IP string literal."))
    })
}

#[cfg(test)]
mod tests;
