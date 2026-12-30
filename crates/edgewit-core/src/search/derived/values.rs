//! What a script gives, as a value of the type of its field.

use edgewit_painless::value::{Object, Value as Given, class_of, show};
use serde_json::{Value, json};

use crate::{
    date_format, date_render,
    error::{ErrorKind, IndexError},
    fields::{Indexed, coerce},
    java_number,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, derived::not_a},
};

/// The Java class of `value`.
pub(super) fn class(value: &Given) -> String {
    class_of(value)
}

/// `value` for a field of the type `kind`, as a document would have it. JSON has no text for a number that is none.
///
/// # Errors
///
/// OpenSearch's, by type.
pub(super) fn indexed(
    kind: &FieldType,
    value: &Given,
    is_inner: bool,
) -> Result<Option<Value>, IndexError> {
    let shown = || show(value);
    Ok(Some(match kind {
        FieldType::Boolean => match (value, shown().as_str()) {
            (Given::Bool(flag), _) => json!(flag),
            (_, "true") => json!(true),
            (_, "false" | "") => json!(false),
            (_, other) => {
                return Err(IndexError::illegal_argument(format!(
                    "Failed to parse value [{other}] as only [true] or [false] are allowed."
                )));
            }
        },
        FieldType::Date(_) => json!(millis(value, is_inner)?),
        FieldType::GeoPoint => {
            let (lat, lon) = place(value)?;
            for (name, given, most) in [("latitude", lat, 90.0), ("longitude", lon, 180.0)] {
                if !(-most..=most).contains(&given) {
                    let given = crate::aggs::render::java_double(given);
                    return Err(IndexError::illegal_argument(format!(
                        "invalid {name} {given}; must be between -{most:.1} and {most:.1}"
                    )));
                }
            }
            json!({"lat": lat, "lon": lon})
        }
        FieldType::Ip => {
            let shown = json!(shown());
            if coerce(kind, &shown).is_none() {
                let shown = shown.as_str().unwrap_or_default();
                let why = format!("'{shown}' is not an IP string literal.");
                return Err(IndexError::illegal_argument(why));
            }
            shown
        }
        FieldType::Long => {
            let shown = shown();
            let number: Result<i64, _> = shown.parse();
            json!(number.map_err(|_| IndexError::number_format(&shown))?)
        }
        FieldType::Double => {
            let shown = shown();
            let number = java_number::parse_double(&shown);
            json!(number.ok_or_else(|| java_number::refusal(&shown))?)
        }
        FieldType::Float => {
            let shown = shown();
            let number = java_number::parse_float(&shown);
            json!(number.ok_or_else(|| java_number::refusal(&shown))?)
        }
        FieldType::Object(_) => return Err(super::query::on_object()),
        _ => match value {
            Given::Text(text) => json!(&**text),
            other => return Err(not_a(&class(other), "java.lang.String")),
        },
    })
    .filter(|value| !value.is_null()))
}

/// The milliseconds of a date, which an object may have as a text.
fn millis(value: &Given, is_inner: bool) -> Result<i64, IndexError> {
    match value {
        Given::Long(millis) => Ok(*millis),
        Given::Text(text) if is_inner => match coerce(&FieldType::Date(None), &json!(&**text)) {
            Some(Indexed::Date(millis)) => Ok(millis),
            _ => Err(IndexError::illegal_argument(format!(
                "failed to parse date field [{text}] with format [{DEFAULT_DATE_FORMAT}]"
            ))),
        },
        other => Err(not_a(&class(other), "java.lang.Long")),
    }
}

fn place(value: &Given) -> Result<(f64, f64), IndexError> {
    if let Given::Object(object) = value
        && let Object::Point(lat, lon) = &**object
    {
        return Ok((*lat, *lon));
    }
    Err(IndexError::of(
        ErrorKind::ClassCastException,
        "geo_point should be in format emit(double lat, double lon) for derived fields",
    ))
}

/// The date `value` in `format`, or in the default one.
///
/// # Errors
///
/// OpenSearch's for a value that is no date, and for a format that is none.
pub(super) fn date(
    value: &Given,
    format: Option<&str>,
    is_inner: bool,
) -> Result<Value, IndexError> {
    if let Some(format) = format {
        date_format::check_given(format)?;
    }
    let format = format.unwrap_or(DEFAULT_DATE_FORMAT);
    Ok(date_render::render(format, millis(value, is_inner)?).into())
}

/// The point `value` as `fields` shows it.
///
/// # Errors
///
/// OpenSearch's for a value that is no point.
pub(super) fn point(value: &Given) -> Result<Value, IndexError> {
    let (lat, lon) = place(value)?;
    Ok(json!({"lat": lat, "lon": lon}))
}
