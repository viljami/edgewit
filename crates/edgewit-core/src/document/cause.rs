//! Why a field refuses a value, which OpenSearch shows as the `caused_by` of the error for its document (ADR 0205).
//! Where OpenSearch's JSON parser refuses it, the parser adds the place in the request, which is left out here.

use serde_json::Value;

use super::preview;
use crate::{
    aggs::render::java_double,
    date_format,
    error::{ErrorKind, IndexError},
    fields, geo, java_number,
    mapping::FieldType,
};

/// The error for a `value`, one item of a list, that `field` does not take; `None` where Edgewit has no words for it.
pub(super) fn of(field: &FieldType, value: &Value) -> Option<IndexError> {
    let illegal = |why: String| Some(IndexError::illegal_argument(why));
    match field {
        FieldType::Boolean => match value {
            Value::String(text) => illegal(format!(
                "Failed to parse value [{text}] as only [true] or [false] are allowed."
            )),
            _ => coercion(format!(
                "Current token ({}) not of boolean type",
                token(value)
            )),
        },
        _ if fields::is_number(field) => number(field, value),
        FieldType::Date(_)
        | FieldType::DateNanos(_)
        | FieldType::Ip
        | FieldType::Keyword
        | FieldType::Text(_)
            if value.is_object() =>
        {
            Some(IndexError::of_kind(
                ErrorKind::IllegalStateException,
                "Can't get text on a START_OBJECT",
            ))
        }
        FieldType::Date(_) | FieldType::DateNanos(_) => date(field, value),
        FieldType::Ip => illegal(format!("'{}' is not an IP string literal.", preview(value))),
        _ => None,
    }
}

fn coercion(why: String) -> Option<IndexError> {
    Some(IndexError::of_kind(ErrorKind::InputCoercionException, why))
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

fn number(field: &FieldType, value: &Value) -> Option<IndexError> {
    if !value.is_number() && !value.is_string() {
        return coercion(format!(
            "Current token ({}) not numeric, cannot use numeric value accessors",
            token(value)
        ));
    }
    let text = preview(value);
    let is_long = matches!(field, FieldType::Long | FieldType::UnsignedLong);
    let no_number = || {
        Some(if is_long {
            IndexError::illegal_argument(format!("For input string: \"{text}\""))
        } else {
            java_number::refusal(&text)
        })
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
    Some(IndexError::illegal_argument(format!(
        "Value [{text}] is out of range for {name}"
    )))
}

fn infinite(why: &str, number: f64) -> Option<IndexError> {
    let shown = java_double(number);
    Some(IndexError::illegal_argument(format!(
        "{why}, but got [{shown}]"
    )))
}

fn date(field: &FieldType, value: &Value) -> Option<IndexError> {
    let format = fields::date_format(field);
    if value == "" {
        return Some(IndexError::illegal_argument("cannot parse empty date"));
    }
    if let Some(moment) = date_format::moment(format, value) {
        return moment.in_nanos().err();
    }
    let why = format!(
        "failed to parse date field [{}] with format [{format}]",
        preview(value)
    );
    let cause = IndexError::of_kind(
        ErrorKind::DateTimeParseException,
        "Failed to parse with all enclosed parsers",
    );
    Some(IndexError::illegal_argument(why).with_caused_by(cause))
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
