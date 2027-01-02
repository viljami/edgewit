//! Why a field refuses a value, which OpenSearch shows as the `caused_by` of the error for its document (ADR 0205).
//! Where OpenSearch's JSON parser refuses it, the parser adds the place in the request, which is left out here.

use serde_json::Value;

use super::{Walk, preview};
use crate::{
    aggs::render::java_double,
    date_format,
    error::{ErrorKind, IndexError},
    fields, geo, java_number,
    mapping::FieldType,
};

impl Walk<'_> {
    /// The error for a `value` that the field at `full`, of the type `kind`, refuses.
    pub(super) fn refusal(&self, full: &str, kind: &str, value: &Value) -> IndexError {
        let shown = match value.as_f64() {
            // Java has made it a `float` by then.
            Some(number)
                if ["float", "half_float", "rank_feature", "sparse_vector"].contains(&kind)
                    && number.abs() > f64::from(f32::MAX) =>
            {
                let sign = if number < 0.0 { "-" } else { "" };
                format!("{sign}Infinity")
            }
            _ => preview(value),
        };
        IndexError::mapper_parsing(format!(
            "failed to parse field [{full}] of type [{kind}] in document with id '{}'. Preview of field's value: '{shown}'",
            self.id,
        ))
    }
}

/// The error for a `value`, one item of a list, that `field` does not take; `None` where Edgewit has no words for it.
pub(super) fn of(field: &FieldType, value: &Value) -> Option<IndexError> {
    let illegal = |why: String| Some(IndexError::illegal_argument(why));
    match field {
        FieldType::Boolean => match value {
            Value::String(text) => illegal(format!(
                "Failed to parse value [{text}] as only [true] or [false] are allowed."
            )),
            _ => Some(coercion(format!(
                "Current token ({}) not of boolean type",
                token(value)
            ))),
        },
        _ if fields::is_number(field) => Some(number(field, value)),
        FieldType::Date(_)
        | FieldType::DateNanos(_)
        | FieldType::Ip
        | FieldType::Keyword
        | FieldType::Text(_)
            if value.is_object() || value.is_array() =>
        {
            Some(IndexError::of_kind(
                ErrorKind::IllegalStateException,
                format!("Can't get text on a {}", token(value)),
            ))
        }
        FieldType::Date(_) | FieldType::DateNanos(_) => date(field, value),
        FieldType::Ip => illegal(format!("'{}' is not an IP string literal.", preview(value))),
        _ => None,
    }
}

/// As [`of`], for a field that has a reason for every value that it does not take: a number, a date or an address.
pub(crate) fn of_number_or_text(field: &FieldType, value: &Value) -> IndexError {
    if value == "" {
        return java_number::refusal("");
    }
    of(field, value).unwrap_or_else(|| IndexError::illegal_argument(preview(value)))
}

/// OpenSearch's error for a `value` that its JSON parser reads no number from.
pub(crate) fn no_number(value: &Value) -> IndexError {
    no_token(token(value))
}

/// As [`no_number`], for the `token` that the parser is at.
pub(crate) fn no_token(token: &str) -> IndexError {
    coercion(format!(
        "Current token ({token}) not numeric, cannot use numeric value accessors"
    ))
}

fn coercion(why: String) -> IndexError {
    IndexError::of_kind(ErrorKind::InputCoercionException, why)
}

/// The name that OpenSearch's JSON parser has for the start of `value`.
fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(true) => "VALUE_TRUE",
        Value::Bool(false) => "VALUE_FALSE",
        Value::Number(number) if number.is_f64() => "VALUE_NUMBER_FLOAT",
        Value::Number(_) => "VALUE_NUMBER_INT",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

fn number(field: &FieldType, value: &Value) -> IndexError {
    if !value.is_number() && !value.is_string() {
        return no_number(value);
    }
    let text = preview(value);
    let is_long = matches!(field, FieldType::Long | FieldType::UnsignedLong);
    let no_number = || {
        if is_long {
            IndexError::illegal_argument(format!("For input string: \"{text}\""))
        } else {
            java_number::refusal(&text)
        }
    };
    let Some(number) = java_number::parse_double(&text) else {
        return no_number();
    };
    let is_int = (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&number.trunc());
    let name = match field {
        FieldType::ScaledFloat(_) => {
            return infinite("[scaled_float] only supports finite values", number);
        }
        FieldType::Double | FieldType::Float | FieldType::HalfFloat => {
            return infinite(
                &format!("[{}] supports only finite values", field.name()),
                number,
            );
        }
        _ if number.is_nan() => return no_number(),
        FieldType::Long if value.is_string() && !java_number::is_decimal(&text) => {
            return no_number();
        }
        FieldType::UnsignedLong => "an unsigned long",
        FieldType::Long if value.is_string() => "a long",
        FieldType::Short if value.is_string() => "a short",
        FieldType::Byte if is_int => "a byte",
        _ if value.is_string() => "an integer",
        _ => {
            let (name, least, most) = match field {
                FieldType::Long => ("long", i64::MIN, i64::MAX),
                FieldType::Short if is_int => ("short", i16::MIN.into(), i16::MAX.into()),
                _ => ("int", i32::MIN.into(), i32::MAX.into()),
            };
            return coercion(format!(
                "Numeric value ({text}) out of range of `{name}` ({least} - {most})"
            ));
        }
    };
    IndexError::illegal_argument(format!("Value [{text}] is out of range for {name}"))
}

fn infinite(why: &str, number: f64) -> IndexError {
    let shown = java_double(number);
    IndexError::illegal_argument(format!("{why}, but got [{shown}]"))
}

fn date(field: &FieldType, value: &Value) -> Option<IndexError> {
    let format = fields::date_format(field);
    if value == "" {
        return Some(IndexError::illegal_argument("cannot parse empty date"));
    }
    if let Some(moment) = date_format::moment(format, value) {
        return moment.in_nanos().err();
    }
    Some(date_format::unreadable(&preview(value), format))
}

/// Checks one `geo_point`, with OpenSearch's error and its cause.
pub(super) fn geo_point(full: &str, value: &Value) -> Result<(), IndexError> {
    let error = IndexError::mapper_parsing(format!(
        "failed to parse field [{full}] of type [geo_point]"
    ));
    geo::parse(value, full)
        .map(|_| ())
        .map_err(|refusal| match refusal {
            geo::Refusal::Malformed(cause) => error.rooted_in(IndexError::parse(cause)),
            // A plain Java exception never becomes the root cause.
            geo::Refusal::OutOfRange(cause) => {
                error.with_caused_by(IndexError::illegal_argument(cause))
            }
        })
}

#[cfg(test)]
mod tests;
