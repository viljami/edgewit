//! The `parameters` of a request, read as OpenSearch reads them.

use serde_json::{Map, Value};

use crate::Fault;

/// The name of the token that `value` begins with.
pub const fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

/// The parameters in `given`; none when the request has none.
pub fn read(given: Option<&Value>) -> Result<Option<&Map<String, Value>>, Fault> {
    match given {
        None => Ok(None),
        Some(Value::Object(fields)) => Ok(Some(fields)),
        Some(other) => Err(Fault::token("START_OBJECT", other)),
    }
}

/// The whole number `name`.
pub fn whole(fields: Option<&Map<String, Value>>, name: &str) -> Result<Option<i32>, Fault> {
    let Some(value) = fields.and_then(|fields| fields.get(name)) else {
        return Ok(None);
    };
    match value {
        Value::Number(number) => {
            let whole = number.as_i64().and_then(|number| number.try_into().ok());
            whole.map(Some).ok_or_else(|| {
                let why = if number.is_f64() {
                    format!("{number} cannot be converted to Integer without data loss")
                } else {
                    format!("Numeric value ({number}) out of range of int")
                };
                Fault::argument(why)
            })
        }
        Value::String(_) => Err(Fault::argument("Integer value passed as String")),
        other => Err(Fault::no_number(other)),
    }
}

/// The text `name`; a number or a flag is read as its text.
pub fn text(fields: Option<&Map<String, Value>>, name: &str) -> Option<String> {
    match fields?.get(name)? {
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The number `name`, which may not be given as a text.
pub fn double(fields: Option<&Map<String, Value>>, name: &str) -> Result<Option<f64>, Fault> {
    match fields.and_then(|fields| fields.get(name)) {
        None => Ok(None),
        Some(value) => number(value).map(Some),
    }
}

/// The number that `value` is, which may not be given as a text.
pub fn number(value: &Value) -> Result<f64, Fault> {
    match value {
        Value::Number(number) => Ok(number.as_f64().unwrap_or(f64::NAN)),
        Value::String(_) => Err(Fault::argument("Double value passed as String")),
        other => Err(Fault::no_number(other)),
    }
}

/// The long whole number `name`.
pub fn long(fields: Option<&Map<String, Value>>, name: &str) -> Result<Option<i64>, Fault> {
    match fields.and_then(|fields| fields.get(name)) {
        None => Ok(None),
        Some(Value::Number(number)) => number.as_i64().map(Some).ok_or_else(|| {
            Fault::argument(if number.is_f64() {
                format!("{number} cannot be converted to Long without data loss")
            } else {
                format!("Numeric value ({number}) out of range of long")
            })
        }),
        Some(Value::String(_)) => Err(Fault::argument("Long value passed as String")),
        Some(other) => Err(Fault::no_number(other)),
    }
}

/// Whether `name` is on.
pub fn flag(fields: Option<&Map<String, Value>>, name: &str) -> Result<Option<bool>, Fault> {
    let Some(value) = fields.and_then(|fields| fields.get(name)) else {
        return Ok(None);
    };
    match value {
        Value::Bool(flag) => Ok(Some(*flag)),
        Value::String(text) => text.parse().map(Some).map_err(|_| {
            Fault::argument(format!(
                "Failed to parse value [{text}] as only [true] or [false] are allowed."
            ))
        }),
        other => {
            let found = token(other);
            let why = format!("Current token ({found}) not of boolean type");
            Err(Fault::new(400, "input_coercion_exception", why))
        }
    }
}
