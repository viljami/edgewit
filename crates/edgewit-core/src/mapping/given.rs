//! The parameters that fields of many types have (ADR 0203): `copy_to` ([`super::copies`]), `null_value` and `coerce`
//! ([`super::values`]), those of words ([`super::words`]), `meta`, and those that OpenSearch reads and that change nothing
//! here.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use serde_json::{Map, Value};

use super::{FieldType, Mappings, Options, copies, values, wildcard, words};
use crate::{
    analysis::params,
    document::preview,
    error::{ErrorKind, IndexError},
    fields,
};

const EAGER: &str = "eager_global_ordinals";
const IGNORE_Z: &str = "ignore_z_value";
pub(super) const META: &str = "meta";
const SKIP_LIST: &str = "skip_list";

/// Those that an update takes over, so that one it does not mention is gone.
const UPDATED: [&str; 6] = [
    copies::PARAM,
    values::COERCE,
    EAGER,
    IGNORE_Z,
    META,
    // Only that of a `geo_point` gets here with another value.
    values::NULL,
];

/// Reads `param` of the field `name` at `path` into `options`; `false` when it is not one of these or the field's type
/// does not have it.
///
/// # Errors
///
/// OpenSearch's for a value it refuses, and Edgewit's `mapper_parsing_exception` for one that only OpenSearch takes.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    (name, field): (&str, &FieldType),
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let kind = wildcard::name_of(options, path, field);
    let is_text = matches!(field, FieldType::Text(text) if text.typed.is_none());
    let is_keyword = kind == "keyword";
    let stored = match param {
        values::NULL if values::has_null(field) => values::null_value(field, value)?,
        _ if value.is_null() && has(kind, field, param) => return Err(null(param, name, kind)),
        copies::PARAM => copies::parse(value),
        values::COERCE if has_coerce(field) => Some(flag(value)?.into()),
        META => meta(name, value)?,
        IGNORE_Z if matches!(field, FieldType::GeoPoint) => Some(ignore_z(name, value)?),
        SKIP_LIST if has_skip_list(field) => flag(value)?.then_some(Value::Bool(true)),
        EAGER if is_text || is_keyword => flag(value)?.then_some(Value::Bool(true)),
        _ => match words::read(options, path, (name, field), param, value)? {
            Some(read) => (!read.is_null()).then_some(read),
            None => return Ok(false),
        },
    };
    if let Some(stored) = stored {
        options
            .entry(path.to_owned())
            .or_default()
            .insert(param.to_owned(), stored);
    }
    Ok(true)
}

/// A whole number that fits 32 bits, as a number or as a text.
///
/// # Errors
///
/// OpenSearch's for any other value.
pub(super) fn int(value: &Value) -> Result<i32, IndexError> {
    let Value::Number(number) = value else {
        let text = params::text(value);
        return text.parse().map_err(|_| IndexError::number_format(&text));
    };
    let number = number.as_f64().unwrap_or_default();
    if number.fract() != 0.0 {
        let why = format!("{number} is not an integer value");
        return Err(IndexError::illegal_argument(why));
    }
    // A whole number has no fraction in Rust's text of it either: `3.0` is `3`.
    let whole = number.to_string().parse();
    whole.map_err(|_| IndexError::of_kind(ErrorKind::ArithmeticException, "integer overflow"))
}

/// Whether a field of the type `kind` has `param`, and refuses `null` for it.
fn has(kind: &str, field: &FieldType, param: &str) -> bool {
    let is_range = matches!(field, FieldType::Range(_));
    let is_word = kind == "keyword" || matches!(field, FieldType::Text(_));
    match param {
        copies::PARAM | META => true,
        values::NULL if matches!(field, FieldType::XyPoint) => false,
        // These refuse `null` before they look at the name, but for the parameters that they read themselves.
        _ if field.is_place() => {
            !["coerce", "ignore_malformed", IGNORE_Z, "orientation"].contains(&param)
        }
        values::COERCE => has_coerce(field),
        SKIP_LIST => has_skip_list(field),
        "locale" | "format" => is_date(field) || is_range,
        "boost" => is_word || is_range,
        "index_options" | EAGER => is_word,
        _ => false,
    }
}

fn has_coerce(field: &FieldType) -> bool {
    fields::is_number(field) || matches!(field, FieldType::Range(_))
}

fn has_skip_list(field: &FieldType) -> bool {
    fields::is_number(field) || is_date(field)
}

fn is_date(field: &FieldType) -> bool {
    matches!(field, FieldType::Date(_) | FieldType::DateNanos(_))
}

pub(super) fn null(param: &str, name: &str, kind: &str) -> IndexError {
    IndexError::mapper_parsing(match kind {
        "geo_point" | "geo_shape" | "xy_point" | "xy_shape" => {
            format!("[{param}] must not have a [null] value")
        }
        _ => format!("[{param}] on mapper [{name}] of type [{kind}] must not have a [null] value"),
    })
}

/// A flag, as OpenSearch reads one.
/// [`flag`] of the setting `key`, which OpenSearch names in its error.
pub(super) fn named_flag(key: &str, value: &Value) -> Result<bool, IndexError> {
    flag(value).map_err(|why| {
        IndexError::illegal_argument(format!("Could not convert [{key}] to boolean"))
            .with_caused_by(why)
    })
}

pub(super) fn flag(value: &Value) -> Result<bool, IndexError> {
    let given = params::text(value);
    given.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{given}] as only [true] or [false] are allowed."
        ))
    })
}

fn unsupported(param: &str, given: &str, name: &str) -> IndexError {
    IndexError::mapper_parsing(format!(
        "[{param}] of [{given}] on field [{name}] is not supported by Edgewit"
    ))
}

/// The texts that `_field_caps` shows with a field; `None` for no texts.
fn meta(name: &str, value: &Value) -> Result<Option<Value>, IndexError> {
    let Value::Object(texts) = value else {
        return Err(IndexError::mapper_parsing(format!(
            "[meta] must be an object, got {}[{}] for field [{name}]",
            java_class(value),
            preview(value)
        )));
    };
    if let Some(other) = texts.values().find(|text| !text.is_string()) {
        return Err(IndexError::mapper_parsing(if other.is_null() {
            format!("[meta] values can't be null (field [{name}])")
        } else {
            format!(
                "[meta] values can only be strings, but got {}[{}] for field [{name}]",
                java_class(other),
                preview(other)
            )
        }));
    }
    Ok((!texts.is_empty()).then(|| value.clone()))
}

/// The name of the class that Java reads `value` as.
pub(crate) fn java_class(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "Boolean",
        Value::Number(number) if number.is_f64() => "Double",
        Value::Number(number)
            if number
                .as_i64()
                .is_some_and(|number| i32::try_from(number).is_ok()) =>
        {
            "Integer"
        }
        Value::Number(number) if number.is_i64() => "Long",
        Value::Number(_) => "BigInteger",
        Value::String(_) => "String",
        Value::Array(_) => "ArrayList",
        Value::Object(_) => "LinkedHashMap",
    }
}

/// Whether a point may have an altitude, which nothing reads.
fn ignore_z(name: &str, value: &Value) -> Result<Value, IndexError> {
    if super::shape::flag(name, IGNORE_Z, value)? {
        Ok(true.into())
    } else {
        Err(unsupported(IGNORE_Z, "false", name))
    }
}

fn is_updated(param: &str) -> bool {
    UPDATED.contains(&param) || words::UPDATED.contains(&param)
}

/// Forgets those of the field at `path` that an update takes over.
pub(super) fn reset(options: &mut Options, path: &str) {
    if let Some(options) = options.get_mut(path) {
        options.retain(|param, _| !is_updated(param));
    }
}

/// The parameters that the field at `path` keeps, as OpenSearch shows them when they would change.
pub(super) fn fixed(
    options: &Options,
    path: &str,
    field: &FieldType,
) -> Vec<(&'static str, String)> {
    let given = |param| options.get(path).and_then(|options| options.get(param));
    let mut out = Vec::new();
    if has_skip_list(field) {
        out.push((SKIP_LIST, given(SKIP_LIST).is_some().to_string()));
    }
    if values::has_null(field) && !matches!(field, FieldType::GeoPoint) {
        out.push((
            values::NULL,
            given(values::NULL).map_or_else(|| "null".to_owned(), values::shown),
        ));
    }
    out
}

/// What `GET` shows of these for a field whose other parameters it shows in its own way.
pub(super) fn shown(given: &Map<String, Value>) -> impl Iterator<Item = (String, Value)> {
    given
        .iter()
        .filter(|(param, _)| is_updated(param))
        .map(|(param, value)| (param.clone(), value.clone()))
}

impl Mappings {
    /// The `meta` of the field at `path`.
    #[must_use]
    pub fn field_meta(&self, path: &str) -> Option<&Map<String, Value>> {
        self.options.get(path)?.get(META)?.as_object()
    }
}

#[cfg(test)]
mod tests;
