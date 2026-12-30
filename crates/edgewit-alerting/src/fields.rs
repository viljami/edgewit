//! Reading the fields of a request's objects, with the plugin's words for what is wrong.

use edgewit_core::{
    error::IndexError,
    painless::{self, Definition},
};
use serde_json::{Map, Value};

use crate::Refusal;

pub type Fields = Map<String, Value>;

/// `value` as an object; `what` names it in the refusal.
///
/// # Errors
///
/// It is something else.
pub fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Fields, Refusal> {
    value
        .as_object()
        .ok_or_else(|| Refusal::bad(format!("[{what}] must be an object")))
}

/// The entries of the list `name`; none without it.
///
/// # Errors
///
/// It is something else.
pub fn list<'a>(fields: &'a Fields, name: &str) -> Result<&'a [Value], Refusal> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(values)) => Ok(values),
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
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(value @ (Value::Number(_) | Value::Bool(_))) => Ok(Some(value.to_string())),
        Some(_) => Err(Refusal::bad(format!("[{name}] must be a text"))),
    }
}

/// The text `name`, which has to be there.
///
/// # Errors
///
/// It is missing, or no text.
pub fn needed(fields: &Fields, name: &str) -> Result<String, Refusal> {
    text(fields, name)?.ok_or_else(|| Refusal::bad(format!("[{name}] is missing")))
}

/// The flag `name`.
///
/// # Errors
///
/// It is something else.
pub fn flag(fields: &Fields, name: &str) -> Result<Option<bool>, Refusal> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(value) => match value.as_str() {
            Some("true") => Ok(Some(true)),
            Some("false") => Ok(Some(false)),
            text => Err(Refusal::bad(format!(
                "Failed to parse value [{}] as only [true] or [false] are allowed.",
                text.map_or_else(|| value.to_string(), str::to_owned)
            ))),
        },
    }
}

/// The script `name`: its text, or `{"source": …, "lang": …, "params": …}`, or the id of a stored one. It is in `lang` unless
/// it says otherwise.
///
/// # Errors
///
/// It is something else.
pub fn script(fields: &Fields, name: &str, lang: &str) -> Result<Option<Definition>, Refusal> {
    let Some(value) = fields.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let refused = |why: IndexError| Refusal::bad(why.reason);
    let node = painless::node(&value.to_string()).map_err(refused)?;
    let script = painless::read_as(&node, lang).map_err(|stopped| refused(*stopped.error))?;
    Ok(Some(script))
}

/// The script `name` where the plugin takes only one in the language `lang` that is written out.
///
/// # Errors
///
/// It is something else.
pub fn script_in(fields: &Fields, name: &str, lang: &str) -> Result<Option<Definition>, Refusal> {
    match fields.get(name) {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => object(value, name)?,
    };
    let script = script(fields, name, lang)?;
    match &script {
        Some(script) if script.is_stored() || script.lang != lang => Err(Refusal::bad(format!(
            "Invalid script language. Allowed languages are [{lang}]"
        ))),
        _ => Ok(script),
    }
}
