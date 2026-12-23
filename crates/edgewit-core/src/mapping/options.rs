//! Mapping parameters that change no field type (spec §4), kept by field path: an object's `dynamic` and `enabled`,
//! `nested` (an object whose array items Edgewit stores as one object's values), the leaf parameters `index`,
//! `doc_values`, `store`, `ignore_above` and `norms`, and a date's `print_format`. `GET` shows them as they were
//! given; `dynamic` and `enabled` decide which document fields are checked and indexed, and [`super::access`] what
//! `index`, `doc_values` and `ignore_above` mean. `store` and `norms` change nothing.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{Dynamic, Mappings, parse_dynamic};
use crate::{
    date_format::{self, FormatError},
    document::preview,
    error::IndexError,
};

/// The parameters of each field that has some, by its dotted path.
pub type Options = BTreeMap<String, Map<String, Value>>;

/// The marker that an object was mapped as `nested`.
pub(super) const NESTED: &str = "nested";

/// Reads `param` of the object at `path` into `options`; `false` for a parameter objects do not have.
pub(super) fn object_param(
    options: &mut Options,
    path: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let stored = match param {
        "dynamic" => Value::from(parse_dynamic(value)?.as_str()),
        "enabled" => Value::Bool(boolean(path, param, value)?),
        _ => return Ok(false),
    };
    options
        .entry(path.to_owned())
        .or_default()
        .insert(param.to_owned(), stored);
    Ok(true)
}

/// The error for the parameters of the field `name` that are not `known` ones of its type.
pub(super) fn unsupported(name: &str, params: &Map<String, Value>, known: &[&str]) -> IndexError {
    let others: Vec<String> = params
        .iter()
        .filter(|(param, _)| !known.contains(&param.as_str()))
        .map(|(param, value)| format!("[{param} : {}]", preview(value)))
        .collect();
    IndexError::mapper_parsing(format!(
        "Mapping definition for [{name}] has unsupported parameters:  {}",
        others.join(" ")
    ))
}

/// Reads a date field's `print_format`, the format its dates are shown in, into `options`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a format Java refuses; Edgewit's `mapper_parsing_exception` for one
/// it does not read.
pub(super) fn print_format(
    options: &mut Options,
    path: &str,
    field: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let format = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    date_format::check(&format).map_err(|error| match error {
        FormatError::Invalid(reason) => IndexError::illegal_argument(format!(
            "Error parsing [format] on field [{field}]: Invalid print format: {reason}"
        )),
        FormatError::Unsupported => IndexError::mapper_parsing(format!(
            "date format [{format}] on field [{field}] is not supported by Edgewit"
        )),
    })?;
    options
        .entry(path.to_owned())
        .or_default()
        .insert("print_format".to_owned(), format.into());
    Ok(true)
}

/// Reads `param` of the leaf at `path` into `options`; `false` for a parameter leaves do not have.
pub(super) fn leaf_param(
    options: &mut Options,
    path: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let stored = match param {
        "index" | "doc_values" | "store" | "norms" => Value::Bool(boolean(path, param, value)?),
        "ignore_above" => {
            let limit = value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                .ok_or_else(|| {
                    IndexError::mapper_parsing(format!(
                        "Failed to parse mapping: [ignore_above] on field [{path}] must be a non-negative integer, \
                         got [{value}]"
                    ))
                })?;
            Value::from(limit)
        }
        _ => return Ok(false),
    };
    options
        .entry(path.to_owned())
        .or_default()
        .insert(param.to_owned(), stored);
    Ok(true)
}

/// The error for a `param` that the field `name` of type `kind` does not have.
pub(super) fn unknown(param: &str, name: &str, kind: &str) -> IndexError {
    IndexError::mapper_parsing(format!(
        "unknown parameter [{param}] on mapper [{name}] of type [{kind}]"
    ))
}

/// Marks the object at `path` as `nested`.
pub(super) fn mark_nested(options: &mut Options, path: &str) {
    options
        .entry(path.to_owned())
        .or_default()
        .insert("type".to_owned(), NESTED.into());
}

/// A boolean parameter, as OpenSearch reads one: `true`, `false`, or those as strings.
fn boolean(path: &str, param: &str, value: &Value) -> Result<bool, IndexError> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        _ => Err(IndexError::mapper_parsing(format!(
            "Failed to parse mapping: Failed to parse value [{value}] as only [true] or [false] are allowed for \
             [{param}] on field [{path}]"
        ))),
    }
}

impl Mappings {
    /// The `dynamic` that applies to new fields of the object at `path` (empty for the root): the nearest object's
    /// own, else the root's.
    #[must_use]
    pub fn dynamic_at(&self, path: &str) -> Dynamic {
        let mut at = path;
        while !at.is_empty() {
            if let Some(dynamic) = self
                .options
                .get(at)
                .and_then(|options| options.get("dynamic"))
                .and_then(Value::as_str)
            {
                return Dynamic::named(dynamic).unwrap_or(Dynamic::Strict);
            }
            at = at.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
        self.dynamic
    }

    /// Whether the object at `path` is indexed: `enabled: false` keeps its content in `_source` only.
    #[must_use]
    pub fn enabled(&self, path: &str) -> bool {
        self.options
            .get(path)
            .and_then(|options| options.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    /// Whether the object at `path` is mapped as `nested`.
    #[must_use]
    pub fn is_nested(&self, path: &str) -> bool {
        self.options
            .get(path)
            .and_then(|options| options.get("type"))
            .and_then(Value::as_str)
            == Some(NESTED)
    }

    /// Whether any object takes new fields (`dynamic: true`, or a dynamic template under `*_allow_templates`), so a
    /// document may add to the mappings.
    #[must_use]
    pub fn may_add_fields(&self) -> bool {
        self.dynamic.maps_fields()
            || self.options.values().any(|options| {
                options
                    .get("dynamic")
                    .and_then(Value::as_str)
                    .and_then(Dynamic::named)
                    .is_some_and(Dynamic::maps_fields)
            })
    }
}
