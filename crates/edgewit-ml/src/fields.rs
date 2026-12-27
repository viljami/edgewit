//! Reading the fields of a request's objects.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::Refusal;

pub type Fields = Map<String, Value>;

/// `value` as an object; `what` names it in the refusal.
///
/// # Errors
///
/// It is none.
pub fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Fields, Refusal> {
    let object = value.as_object();
    object.ok_or_else(|| Refusal::bad(format!("[{what}] must be an object")))
}

/// The entries of the list `name`; `None` without it.
///
/// # Errors
///
/// It is no list.
pub fn list<'a>(fields: &'a Fields, name: &str) -> Result<Option<&'a [Value]>, Refusal> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(values)) => Ok(Some(values)),
        Some(_) => Err(Refusal::bad(format!("[{name}] must be a list"))),
    }
}

/// The text `name`; a number or a boolean counts as its text, as in OpenSearch.
///
/// # Errors
///
/// It is a list or an object.
pub fn text(fields: &Fields, name: &str) -> Result<Option<String>, Refusal> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(_) | Value::Object(_)) => {
            Err(Refusal::bad(format!("[{name}] must be a text")))
        }
        Some(value) => Ok(Some(written(value))),
    }
}

/// The flag `name`.
///
/// # Errors
///
/// It is neither `true` nor `false`.
pub fn flag(fields: &Fields, name: &str) -> Result<Option<bool>, Refusal> {
    match text(fields, name)?.as_deref() {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(other) => Err(Refusal::bad(format!(
            "Failed to parse value [{other}] as only [true] or [false] are allowed."
        ))),
    }
}

/// The object `name`, each value as text: a text as it is, all else as JSON.
///
/// # Errors
///
/// It is no object.
pub fn texts(fields: &Fields, name: &str) -> Result<Option<BTreeMap<String, String>>, Refusal> {
    let Some(value) = fields.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let entries = object(value, name)?.iter();
    Ok(Some(
        entries
            .map(|(name, value)| (name.clone(), written(value)))
            .collect(),
    ))
}

/// A text as it is, and all else as JSON.
#[must_use]
pub fn written(value: &Value) -> String {
    let text = value.as_str().map(str::to_owned);
    text.unwrap_or_else(|| value.to_string())
}

/// Refuses the fields that would change what a request does, but that Edgewit does not follow.
///
/// # Errors
///
/// One of `names` is set.
pub fn unsupported(fields: &Fields, names: &[&str]) -> Result<(), Refusal> {
    let set = |name: &&&str| {
        fields
            .get(**name)
            .is_some_and(|value| !matches!(value, Value::Null | Value::Bool(false)))
    };
    match names.iter().find(set) {
        Some(name) => Err(Refusal::bad(format!(
            "[{name}] is not supported by Edgewit"
        ))),
        None => Ok(()),
    }
}
