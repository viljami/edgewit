//! How a field reads the values of a document (ADR 0203): `null_value`, which stands for a `null`, and `coerce: false`,
//! with which a number field takes numbers only, and an integer one no fractions.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/null-value/>
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/coerce/>

use serde_json::{Number, Value, json};

use super::{FieldType, Mappings, given};
use crate::{
    aggs::render::java_double, analysis::params, document::preview, error::IndexError, fields, geo,
    java_number,
};

pub(super) const NULL: &str = "null_value";
pub(super) const COERCE: &str = "coerce";

/// Whether a field of this type may have a `null_value`.
pub(super) fn has_null(field: &FieldType) -> bool {
    fields::is_number(field)
        || matches!(
            field,
            FieldType::Keyword
                | FieldType::Boolean
                | FieldType::Date(_)
                | FieldType::DateNanos(_)
                | FieldType::Ip
                | FieldType::GeoPoint
        )
}

/// The `null_value` of `field` as `GET` shows it; `None` for `null`.
///
/// # Errors
///
/// OpenSearch's for a value that a number, `boolean` or `geo_point` field cannot have. It takes any text for the other
/// types, and leaves out one that is no date or address.
pub(super) fn null_value(field: &FieldType, value: &Value) -> Result<Option<Value>, IndexError> {
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(match field {
        FieldType::Boolean => given::flag(value)?.into(),
        FieldType::GeoPoint => {
            let point = geo::parse(value, "").map_err(|refusal| match refusal {
                geo::Refusal::Malformed(why) => IndexError::illegal_argument(why),
                geo::Refusal::OutOfRange(why) => IndexError::illegal_argument(
                    why.strip_suffix(" for ").unwrap_or(&why).to_owned(),
                ),
            })?;
            json!({ "lat": point.lat, "lon": point.lon })
        }
        _ if let Some(range) = whole(field) => integer(&range, &preview(value))?,
        _ if fields::is_number(field) => fraction(field, &preview(value))?,
        _ => preview(value).into(),
    }))
}

/// The `null_value` of a `token_count`, which OpenSearch reads as any setting that is a whole number.
///
/// # Errors
///
/// OpenSearch's for a value that is none.
pub(super) fn null_count(value: &Value) -> Result<Option<Value>, IndexError> {
    if value.is_null() {
        return Ok(None);
    }
    let text = preview(value);
    if let Ok(whole) = text.parse::<i32>() {
        return Ok(Some(whole.into()));
    }
    Err(if value.is_f64() {
        IndexError::illegal_argument(format!("{text} is not an integer value"))
    } else {
        IndexError::number_format(&text)
    })
}

/// The `value` of a query as `field`, a number, reads it exactly: a fraction is no integer.
///
/// # Errors
///
/// OpenSearch's for a value that is none.
pub(crate) fn exact(field: &FieldType, value: &Value) -> Result<Value, IndexError> {
    let text = preview(value);
    if java_number::parse_double(&text).is_none() {
        return Err(match field {
            FieldType::Long => IndexError::number_format(&text),
            _ => java_number::refusal(&text),
        });
    }
    match whole(field) {
        Some(range) => integer(&range, &text),
        None => fraction(field, &text),
    }
}

/// An integer type: its name in OpenSearch's errors, that of the class Java reads it into, and its range.
struct Whole {
    name: &'static str,
    class: &'static str,
    min: i128,
    max: i128,
}

fn whole(field: &FieldType) -> Option<Whole> {
    let (name, class, min, max) = match field {
        FieldType::Long => ("a long", "Long", i64::MIN.into(), i64::MAX.into()),
        FieldType::Integer => ("an integer", "Integer", i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => ("a short", "Short", i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => ("a byte", "Integer", i8::MIN.into(), i8::MAX.into()),
        FieldType::UnsignedLong => ("an unsigned long", "BigInteger", 0, u64::MAX.into()),
        _ => return None,
    };
    Some(Whole {
        name,
        class,
        min,
        max,
    })
}

fn not_a_number(text: &str) -> IndexError {
    IndexError::illegal_argument(format!("For input string: \"{text}\""))
}

fn integer(range: &Whole, text: &str) -> Result<Value, IndexError> {
    let outside = || {
        let why = format!("Value [{text}] is out of range for {}", range.name);
        IndexError::illegal_argument(why)
    };
    let digits = text.strip_prefix('+').unwrap_or(text);
    let whole = if let Ok(whole) = digits.parse::<i128>() {
        whole
    } else {
        let number = java_number::parse_double(text).ok_or_else(|| not_a_number(text))?;
        if number.fract() != 0.0 {
            let why = format!("Value [{text}] has a decimal part");
            return Err(IndexError::illegal_argument(why));
        }
        format!("{number:.0}").parse().map_err(|_| outside())?
    };
    if !(range.min..=range.max).contains(&whole) {
        return Err(outside());
    }
    Number::from_i128(whole)
        .map(Value::from)
        .ok_or_else(outside)
}

fn fraction(field: &FieldType, text: &str) -> Result<Value, IndexError> {
    let number = java_number::parse_double(text).ok_or_else(|| not_a_number(text))?;
    // A `float` and a `half_float` are shown with the digits that a `float` has.
    let number = match (field, java_number::parse_float(text)) {
        (FieldType::Float | FieldType::HalfFloat, Some(single)) => {
            single.to_string().parse().unwrap_or(number)
        }
        _ => number,
    };
    let most = match field {
        // Lucene rounds what is above to infinity.
        FieldType::HalfFloat => 65_519.996,
        _ => f64::MAX,
    };
    if !number.is_finite() || number.abs() > most {
        return Err(IndexError::illegal_argument(format!(
            "[{}] supports only finite values, but got [{}]",
            field.name(),
            java_double(number)
        )));
    }
    Ok(number.into())
}

/// A stored `null_value` as Java writes it in an error.
pub(super) fn shown(value: &Value) -> String {
    match value.as_f64() {
        Some(number) if value.is_f64() => java_double(number),
        _ => params::text(value),
    }
}

/// Why `field` refuses `value` with `coerce: false`; `None` when it does not.
#[must_use]
pub(crate) fn uncoerced(field: &FieldType, value: &Value) -> Option<String> {
    let whole = whole(field);
    let class = match (&whole, field) {
        (Some(whole), _) => whole.class,
        (None, FieldType::Float | FieldType::HalfFloat) => "Float",
        (None, _) => "Double",
    };
    match value {
        Value::String(_) => Some(format!("{class} value passed as String")),
        Value::Number(number)
            if whole.is_some() && number.as_f64().is_some_and(|number| number.fract() != 0.0) =>
        {
            Some(format!(
                "{number} cannot be converted to {class} without data loss"
            ))
        }
        _ => None,
    }
}

impl Mappings {
    /// What the index has of a `null` in the field at `path`.
    #[must_use]
    pub fn null_value(&self, path: &str) -> Option<&Value> {
        self.options.get(path)?.get(NULL)
    }

    /// Whether the number field at `path` reads texts, and an integer one the whole part of a fraction.
    #[must_use]
    pub fn coerces(&self, path: &str) -> bool {
        let given = self.options.get(path).and_then(|given| given.get(COERCE));
        given.and_then(Value::as_bool).unwrap_or(!self.skips.strict)
    }
}

#[cfg(test)]
mod tests;
