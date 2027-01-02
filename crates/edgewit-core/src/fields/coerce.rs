//! One value of a document as its field indexes it, with OpenSearch's coercions.

use serde_json::Value;

use super::Indexed;
use crate::{
    date_format, decimal, features,
    geo::shape::{self, Geometry, Reading, Surface, pieces::Indexable, plane::point},
    java_number,
    mapping::{FieldType, binary},
    unsigned,
};

/// One scalar value (not null, not an array, not an object) as `field` indexes it, with OpenSearch's coercions;
/// `None` when it does not fit.
#[must_use]
pub fn coerce(field: &FieldType, value: &Value) -> Option<Indexed> {
    match field {
        FieldType::Keyword => match value {
            Value::String(text) => Some(Indexed::Keyword(text.clone())),
            Value::Number(_) | Value::Bool(_) => Some(Indexed::Keyword(value.to_string())),
            _ => None,
        },
        FieldType::Long => integer(value, i64::MIN, i64::MAX),
        FieldType::Integer => integer(value, i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => integer(value, i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => integer(value, i8::MIN.into(), i8::MAX.into()),
        FieldType::Double => float(value).map(Indexed::Double),
        FieldType::Float => single(value).map(|number| Indexed::Double(f64::from(number))),
        FieldType::UnsignedLong => unsigned::cut(value).map(Indexed::Unsigned),
        FieldType::HalfFloat => single(value)
            .filter(|number| decimal::half(*number).is_some())
            .map(Indexed::Half),
        FieldType::ScaledFloat(factor) => {
            float(value).map(|number| Indexed::Double(factor.round(number)))
        }
        FieldType::Boolean => match value {
            Value::Bool(flag) => Some(Indexed::Bool(*flag)),
            Value::String(text) if text == "true" => Some(Indexed::Bool(true)),
            Value::String(text) if text == "false" || text.is_empty() => Some(Indexed::Bool(false)),
            _ => None,
        },
        FieldType::Date(_) => {
            date_format::millis(super::date_format(field), value).map(Indexed::Date)
        }
        FieldType::DateNanos(_) => date_format::moment(super::date_format(field), value)?
            .in_nanos()
            .ok()
            .map(Indexed::Nanos),
        FieldType::Ip => crate::ip::encode(value.as_str()?).map(Indexed::Keyword),
        FieldType::GeoPoint => {
            crate::geo::parse_wrapped(value).map(|point| Indexed::Keyword(point.indexed()))
        }
        FieldType::Text(text) => match value {
            Value::String(string) => Some(Indexed::Text(string.clone(), text.index_analyzer())),
            Value::Number(_) | Value::Bool(_) => {
                Some(Indexed::Text(value.to_string(), text.index_analyzer()))
            }
            _ => None,
        },
        FieldType::Binary(true) => {
            let bytes = binary::decode(value.as_str()?)?;
            Some(Indexed::Keyword(binary::encode(&bytes)))
        }
        FieldType::Hll(_) => Some(Indexed::Keyword(value.as_str()?.to_owned())),
        FieldType::GeoShape(field) => shaped(value, field.reading(Surface::Globe)),
        FieldType::XyShape(field) => shaped(value, field.reading(Surface::Plane)),
        FieldType::XyPoint => {
            let place = Geometry::Point(point::read(value, true).ok()?);
            let shape = Indexable::on_plane(&place).ok()?;
            Some(Indexed::Shape(Box::new(shape)))
        }
        // What the index keeps depends on the mapping ([`super::walk`]); this is what `fields` shows.
        FieldType::RankFeature => features::read(value).ok().map(Indexed::Half),
        FieldType::Binary(false)
        | FieldType::Object(_)
        | FieldType::FlatObject
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
        | FieldType::Completion(_)
        | FieldType::Knn(_)
        | FieldType::Range(_)
        | FieldType::Alias(_) => None,
        FieldType::Multi(_) => coerce(field.main(), value),
    }
}

fn shaped(value: &Value, how: Reading) -> Option<Indexed> {
    let shape = shape::read(value, how).ok()?;
    let shape = Indexable::on(&shape, how).ok()?;
    Some(Indexed::Shape(Box::new(shape)))
}

fn integer(value: &Value, min: i64, max: i64) -> Option<Indexed> {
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
fn single(value: &Value) -> Option<f32> {
    let number = match value {
        Value::Number(number) => number.to_string().parse().ok(),
        Value::String(text) => java_number::parse_float(text),
        _ => None,
    };
    number.filter(|number: &f32| number.is_finite())
}

fn float(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => java_number::parse_double(text),
        _ => None,
    }?;
    number.is_finite().then_some(number)
}
