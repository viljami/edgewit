//! Reads the fields of a JSON object the way OpenSearch's object parsers do.

use serde_json::{Map, Value};

use crate::Refusal;

/// The type of the error for a field that OpenSearch's object parsers refuse.
pub(crate) const WRONG: &str = "x_content_parse_exception";

/// The fields of the object `parser`.
pub(crate) struct Fields<'a> {
    parser: &'static str,
    fields: &'a Map<String, Value>,
}

impl<'a> Fields<'a> {
    /// Those of `body`, all of which are among `known`.
    pub fn of(parser: &'static str, body: &'a Value, known: &[&str]) -> Result<Self, Refusal> {
        let found = Self::some_of(parser, body)?;
        match found
            .fields
            .keys()
            .find(|name| !known.contains(&name.as_str()))
        {
            Some(name) => Err(Refusal::new(
                WRONG,
                format!("[{parser}] unknown field [{name}]"),
            )),
            None => Ok(found),
        }
    }

    /// Those of `body`, where others may be too.
    pub fn some_of(parser: &'static str, body: &'a Value) -> Result<Self, Refusal> {
        match body {
            Value::Object(fields) => Ok(Self { parser, fields }),
            other => Err(Refusal::parsing(format!(
                "[{parser}] Expected START_OBJECT but was: {}",
                token(other)
            ))),
        }
    }

    pub fn get(&self, name: &str) -> Option<&'a Value> {
        self.fields.get(name)
    }

    /// The error for a `value` that the field `name` cannot have.
    pub fn wrong(&self, name: &str, value: &Value) -> Refusal {
        let parser = self.parser;
        let kind = token(value);
        let reason = format!("[{parser}] {name} doesn't support values of type: {kind}");
        Refusal::new(WRONG, reason)
    }

    fn read<T>(
        &self,
        name: &str,
        read: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, Refusal> {
        self.get(name)
            .map(|value| read(value).ok_or_else(|| self.wrong(name, value)))
            .transpose()
    }

    /// A text, or a number as a text.
    pub fn text(&self, name: &str) -> Result<Option<String>, Refusal> {
        self.read(name, text)
    }

    pub fn number(&self, name: &str) -> Result<Option<f32>, Refusal> {
        self.read(name, number)
    }

    pub fn whole(&self, name: &str) -> Result<Option<i64>, Refusal> {
        self.read(name, |value| match value {
            Value::String(text) => text.parse().ok(),
            value => value.as_i64(),
        })
    }

    pub fn boolean(&self, name: &str) -> Result<Option<bool>, Refusal> {
        self.read(name, |value| match value {
            Value::Bool(value) => Some(*value),
            Value::String(text) => text.parse().ok(),
            _ => None,
        })
    }

    /// A list, or a single value for a list of it.
    fn list<T>(
        &self,
        name: &str,
        read: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<Option<Vec<T>>, Refusal> {
        self.read(name, |value| match value {
            Value::Array(items) => items.iter().map(&read).collect(),
            value => read(value).map(|value| vec![value]),
        })
    }

    pub fn texts(&self, name: &str) -> Result<Option<Vec<String>>, Refusal> {
        self.list(name, text)
    }

    pub fn numbers(&self, name: &str) -> Result<Option<Vec<f32>>, Refusal> {
        self.list(name, number)
    }

    pub fn wholes(&self, name: &str) -> Result<Option<Vec<i64>>, Refusal> {
        self.list(name, Value::as_i64)
    }

    pub fn values(&self, name: &str) -> Result<Option<&'a [Value]>, Refusal> {
        self.read(name, |value| match value {
            Value::Array(items) => Some(items.as_slice()),
            Value::Object(_) => Some(std::slice::from_ref(value)),
            _ => None,
        })
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn number(value: &Value) -> Option<f32> {
    use num_traits::AsPrimitive;
    let number: f64 = match value {
        Value::String(text) => text.trim().parse().ok()?,
        value => value.as_f64()?,
    };
    Some(number.as_())
}

fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

#[cfg(test)]
mod tests;
