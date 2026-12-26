//! Reading the fields of a request, besides what [`edgewit_ml::fields`] reads.

use edgewit_ml::{
    Refusal,
    fields::{Fields, list, object, text, written},
};
use serde_json::Value;

/// The whole number `name`.
pub fn number(fields: &Fields, name: &str) -> Result<Option<i64>, Refusal> {
    let Some(text) = text(fields, name)? else {
        return Ok(None);
    };
    text.parse().map(Some).map_err(|_| Refusal {
        kind: "number_format_exception",
        ..Refusal::bad(format!("For input string: \"{text}\""))
    })
}

/// The number `name`.
pub fn fraction(fields: &Fields, name: &str) -> Result<Option<f64>, Refusal> {
    let Some(text) = text(fields, name)? else {
        return Ok(None);
    };
    text.parse().map(Some).map_err(|_| Refusal {
        kind: "number_format_exception",
        ..Refusal::bad(format!("For input string: \"{text}\""))
    })
}

/// The texts in the list `name`.
pub fn words(fields: &Fields, name: &str) -> Result<Option<Vec<String>>, Refusal> {
    let list = list(fields, name)?;
    Ok(list.map(|list| list.iter().map(written).collect()))
}

/// The object `name`.
pub fn map(fields: &Fields, name: &str) -> Result<Option<Fields>, Refusal> {
    let value = fields.get(name).filter(|value| !value.is_null());
    let map = value.map(|value: &Value| object(value, name).cloned());
    map.transpose()
}
