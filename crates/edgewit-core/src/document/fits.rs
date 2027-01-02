//! Whether a value fits the type of its field.

use serde_json::Value;

use crate::{
    date_format, fields, java_number,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, binary},
};

/// Whether one value (not null, not an array) fits `field`, with OpenSearch's coercions: numbers and booleans in
/// strings, fractions truncated for integer types.
pub(crate) fn fits(field: &FieldType, value: &Value) -> bool {
    match field {
        FieldType::Keyword | FieldType::Text(_) | FieldType::Binary(false) => !value.is_object(),
        FieldType::Long => {
            value.as_str().is_none_or(java_number::is_decimal)
                && integer(value, i64::MIN.into(), i64::MAX.into())
        }
        FieldType::Integer => integer(value, i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => integer(value, i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => integer(value, i8::MIN.into(), i8::MAX.into()),
        FieldType::Double | FieldType::ScaledFloat(_) => float(value, f64::MAX),
        FieldType::Float => float(value, f64::from(f32::MAX)),
        FieldType::HalfFloat | FieldType::UnsignedLong | FieldType::DateNanos(_) => {
            fields::coerce(field, value).is_some()
        }
        FieldType::Boolean => {
            matches!(value, Value::Bool(_)) || matches!(value.as_str(), Some("true" | "false" | ""))
        }
        FieldType::Date(format) => {
            date_format::parses(format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT), value)
        }
        FieldType::Ip => value.as_str().and_then(crate::ip::encode).is_some(),
        FieldType::GeoPoint => crate::geo::parse(value, "").is_ok(),
        FieldType::Binary(true) => value.as_str().and_then(binary::decode).is_some(),
        FieldType::RankFeature => value.is_number() || value.is_string(),
        FieldType::Hll(_) => value.is_string(),
        FieldType::FlatObject
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator => value.is_object(),
        FieldType::Multi(_) => fits(field.main(), value),
        FieldType::Object(_)
        | FieldType::Completion(_)
        | FieldType::Knn(_)
        | FieldType::Alias(_)
        | FieldType::Range(_)
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_) => false,
    }
}

/// A whole number in `min..=max`, or a fraction whose whole part is, given as a JSON number or a string.
fn integer(value: &Value, min: i128, max: i128) -> bool {
    let whole = match value {
        Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
            .or_else(|| number.as_f64().and_then(truncate)),
        Value::String(text) => text
            .parse::<i128>()
            .ok()
            .or_else(|| java_number::parse_double(text).and_then(truncate)),
        _ => None,
    };
    whole.is_some_and(|whole| (min..=max).contains(&whole))
}

/// The whole part of a finite `f64` that fits an `i128`.
fn truncate(value: f64) -> Option<i128> {
    let whole = value.trunc();
    // Beyond 1.7e38 an i128 cannot hold it, and every integer type refuses it anyway.
    if !whole.is_finite() || whole.abs() >= 1.7e38 {
        return None;
    }
    format!("{whole:.0}").parse().ok()
}

/// A finite number within `±max`, given as a JSON number or a string.
fn float(value: &Value, max: f64) -> bool {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => java_number::parse_double(text),
        _ => None,
    };
    number.is_some_and(|number| number.is_finite() && number.abs() <= max)
}
