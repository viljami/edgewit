//! What a tool brings, and the parts of an agent's answer.

use serde_json::{Map, Value, json};

use edgewit_ml::jsonpath::Path;

use crate::{Params, is_on};

/// The parameter with the path to the part of the output that is wanted.
const FILTER: &str = "output_filter";

/// What a tool brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Text(String),
    Value(Value),
    /// The parts of an answer, of a model or of another agent.
    Parts(Vec<Value>),
}

/// The part `name` with a text.
#[must_use]
pub fn part(name: &str, text: &str) -> Value {
    json!({"name": name, "result": text})
}

/// The answer of an agent with these parts.
#[must_use]
pub fn answer(parts: &[Value]) -> Value {
    json!({"inference_results": [{"output": parts}]})
}

fn text_of(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

impl Output {
    /// The output as text.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Value(value) => text_of(value),
            Self::Parts(parts) => answer(parts).to_string(),
        }
    }

    /// The output as text, of several parts the first.
    #[must_use]
    pub fn short(&self) -> String {
        let Self::Parts(parts) = self else {
            return self.text();
        };
        let first = parts.first().unwrap_or(&Value::Null);
        match (&first["dataAsMap"], &first["result"]) {
            (Value::Null, Value::Null) => String::new(),
            (Value::Null, text) => text_of(text),
            (map, _) => map.to_string(),
        }
    }

    /// The part of the output that `params` want, if there is one.
    #[must_use]
    pub fn filtered(self, params: &Params) -> Self {
        let path = params.get(FILTER).and_then(|path| Path::parse(path).ok());
        let found = path.and_then(|path| {
            let whole: Value = serde_json::from_str(&self.text()).ok()?;
            path.read(&whole)
        });
        found.map_or(self, |found| Self::Text(text_of(&found)))
    }

    /// The answer of an agent that has done nothing else.
    #[must_use]
    pub fn alone(self) -> Vec<Value> {
        match self {
            Self::Parts(parts) => parts,
            other => vec![part("response", &other.text())],
        }
    }

    /// The parts of the answer of an agent, whose tool `name` with `params` this is the output of.
    #[must_use]
    pub fn named(self, name: &str, params: &Params) -> Vec<Value> {
        let long = format!("{name}.output");
        if params.contains_key(FILTER) {
            return vec![part(&long, &self.filtered(params).text())];
        }
        match self {
            Self::Parts(parts) => parts,
            other if is_on(params, "return_data_as_map") => {
                let text = other.text();
                let value = serde_json::from_str(&text).ok();
                let value = value.filter(|value: &Value| value.is_object() || value.is_array());
                let map = Map::from_iter([("output".to_owned(), value.unwrap_or(text.into()))]);
                vec![json!({"name": long, "dataAsMap": map})]
            }
            other => vec![part(name, &other.text())],
        }
    }
}

#[cfg(test)]
mod tests;
