//! The parameters that fields of many types have (ADR 0203): `copy_to` ([`super::copies`]), `null_value` and `coerce`
//! ([`super::values`]), `meta`, and those that OpenSearch reads and that change nothing here.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use serde_json::{Map, Value};

use super::{FieldType, Mappings, Options, TextField, copies, values, wildcard};
use crate::{analysis::params, document::preview, error::IndexError, fields};

const EAGER: &str = "eager_global_ordinals";
const IGNORE_Z: &str = "ignore_z_value";
const META: &str = "meta";
const SIMILARITY: &str = "similarity";
const SKIP_LIST: &str = "skip_list";

/// Those that an update takes over, so that one it does not mention is gone.
const UPDATED: [&str; 8] = [
    copies::PARAM,
    values::COERCE,
    EAGER,
    IGNORE_Z,
    "index_options",
    META,
    SIMILARITY,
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
    let is_text = matches!(field, FieldType::Text(_));
    let is_keyword = kind == "keyword";
    let stored = match param {
        values::NULL if values::has_null(field) => values::null_value(field, value)?,
        _ if value.is_null() && has(kind, field, param) => return Err(null(param, name, kind)),
        copies::PARAM => copies::parse(value),
        values::COERCE if fields::is_number(field) => Some(flag(value)?.into()),
        META => meta(name, value)?,
        IGNORE_Z if matches!(field, FieldType::GeoPoint) => Some(ignore_z(name, value)?),
        SKIP_LIST if has_skip_list(field) => flag(value)?.then_some(Value::Bool(true)),
        EAGER if is_text || is_keyword => flag(value)?.then_some(Value::Bool(true)),
        SIMILARITY if is_text || is_keyword => similarity(name, value)?,
        "index_options" if !is_match_only(field) && (is_text || is_keyword) => {
            index_options(name, is_text, value)?
        }
        "boost" if is_text || is_keyword || is_date(field) || kind == "boolean" => {
            boost(name, value)?
        }
        // OpenSearch warns that they have no effect, and forgets them.
        "boost" | SIMILARITY | "index_options" if !is_match_only(field) => None,
        _ => return Ok(false),
    };
    if let Some(stored) = stored {
        options
            .entry(path.to_owned())
            .or_default()
            .insert(param.to_owned(), stored);
    }
    Ok(true)
}

/// Whether a field of the type `kind` has `param`, and refuses `null` for it.
fn has(kind: &str, field: &FieldType, param: &str) -> bool {
    let is_word = kind == "keyword" || matches!(field, FieldType::Text(_));
    match param {
        copies::PARAM | META => true,
        // The two refuse `null` before they look at the name, but for the parameters that they read themselves.
        _ if ["geo_point", "geo_shape"].contains(&kind) => {
            !["coerce", "ignore_malformed", IGNORE_Z, "orientation"].contains(&param)
        }
        values::COERCE => fields::is_number(field),
        SKIP_LIST => has_skip_list(field),
        "boost" | "index_options" | EAGER => is_word,
        _ => false,
    }
}

fn has_skip_list(field: &FieldType) -> bool {
    fields::is_number(field) || is_date(field)
}

fn is_date(field: &FieldType) -> bool {
    matches!(field, FieldType::Date(_) | FieldType::DateNanos(_))
}

fn is_match_only(field: &FieldType) -> bool {
    matches!(field, FieldType::Text(TextField { match_only, .. }) if *match_only)
}

fn null(param: &str, name: &str, kind: &str) -> IndexError {
    IndexError::mapper_parsing(match kind {
        "geo_point" | "geo_shape" => format!("[{param}] must not have a [null] value"),
        _ => format!("[{param}] on mapper [{name}] of type [{kind}] must not have a [null] value"),
    })
}

/// A flag, as OpenSearch reads one.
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
fn java_class(value: &Value) -> &'static str {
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

fn similarity(name: &str, value: &Value) -> Result<Option<Value>, IndexError> {
    match value {
        Value::Null => Ok(None),
        _ if value == "BM25" => Ok(Some(value.clone())),
        _ if value == "boolean" => Err(unsupported(SIMILARITY, "boolean", name)),
        _ => Err(IndexError::mapper_parsing(format!(
            "Unknown Similarity type [{}] for field [{name}]",
            params::text(value)
        ))),
    }
}

/// What the index keeps of a word. Only the default can be asked for, and `offsets`, which make highlighting faster in
/// OpenSearch.
fn index_options(name: &str, is_text: bool, value: &Value) -> Result<Option<Value>, IndexError> {
    let given = params::text(value);
    let (default, others): (_, &[&str]) = if is_text {
        ("positions", &["docs", "freqs"])
    } else {
        ("docs", &["freqs"])
    };
    match given.as_str() {
        given if given == default => Ok(None),
        "offsets" if is_text => Ok(Some(given.into())),
        given if others.contains(&given) => Err(unsupported("index_options", given, name)),
        given => {
            let accepted = if is_text {
                "positions, docs, freqs, offsets"
            } else {
                "docs, freqs"
            };
            Err(IndexError::mapper_parsing(format!(
                "Unknown value [{given}] for field [index_options] - accepted values are [{accepted}]"
            )))
        }
    }
}

/// The weight of the field in every query, of which only 1 is supported.
fn boost(name: &str, value: &Value) -> Result<Option<Value>, IndexError> {
    let given = params::text(value);
    match crate::java_number::parse_float(&given) {
        Some(1.0) => Ok(None),
        Some(_) => Err(unsupported("boost", &given, name)),
        None => Err(IndexError::number_format(&given)),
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

/// Forgets those of the field at `path` that an update takes over.
pub(super) fn reset(options: &mut Options, path: &str) {
    if let Some(options) = options.get_mut(path) {
        options.retain(|param, _| !UPDATED.contains(&param.as_str()));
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
        .filter(|(param, _)| UPDATED.contains(&param.as_str()))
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
