//! Reads the fields of an object.

use serde_json::{Map, Value};

use crate::Refusal;

pub struct Fields<'a>(pub &'a Map<String, Value>);

impl<'a> Fields<'a> {
    pub fn of(value: &'a Value, what: &str) -> Result<Self, Refusal> {
        let fields = value.as_object().map(Self);
        fields.ok_or_else(|| Refusal::bad(format!("[{what}] must be an object")))
    }

    /// The field `name`, unless it is `null`.
    pub fn get(&self, name: &str) -> Option<&'a Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    pub fn text(&self, name: &str) -> Result<Option<String>, Refusal> {
        self.read(name, "text", |value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
            _ => None,
        })
    }

    pub fn whole(&self, name: &str) -> Result<Option<i64>, Refusal> {
        self.read(name, "a whole number", |value| match value {
            Value::String(text) => text.parse().ok(),
            value => value.as_i64(),
        })
    }

    pub fn flag(&self, name: &str) -> Result<Option<bool>, Refusal> {
        self.read(name, "true or false", |value| match value.as_str() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => value.as_bool(),
        })
    }

    pub fn list(&self, name: &str) -> Result<Option<&'a Vec<Value>>, Refusal> {
        self.read(name, "a list", Value::as_array)
    }

    pub fn texts(&self, name: &str) -> Result<Option<Vec<String>>, Refusal> {
        self.read(name, "a list of texts", |value| {
            let texts = value.as_array()?.iter();
            texts.map(|text| text.as_str().map(str::to_owned)).collect()
        })
    }

    fn read<T>(
        &self,
        name: &str,
        what: &str,
        read: impl FnOnce(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, Refusal> {
        let Some(value) = self.get(name) else {
            return Ok(None);
        };
        let read = read(value).map(Some);
        read.ok_or_else(|| Refusal::bad(format!("[{name}] must be {what}, not [{value}]")))
    }
}
