//! What a model answers, in the form of OpenSearch's `_predict`.

use serde::Serialize;
use serde_json::{Map, Value, json};

/// The types of numbers that an answer may have, with the names that a path to them has.
const NUMBERS: [&str; 12] = [
    "FLOAT32", "FLOAT64", "FLOAT16", "UINT8", "INT32", "INT8", "INT64", "BOOLEAN", "UNKNOWN",
    "STRING", "BINARY", "UBINARY",
];

/// One part of an answer: numbers, or the JSON that the model server sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tensor {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<Vec<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(rename = "dataAsMap", skip_serializing_if = "Option::is_none")]
    pub data_as_map: Option<Map<String, Value>>,
}

impl Tensor {
    /// Numbers.
    #[must_use]
    pub fn numbers(name: &str, data_type: &str, data: Vec<Value>) -> Self {
        Self {
            name: name.to_owned(),
            data_type: Some(data_type.to_owned()),
            shape: Some(vec![data.len()]),
            data: Some(data),
            result: None,
            data_as_map: None,
        }
    }

    /// What a model inside Edgewit makes, each number with as few digits as it takes to tell it from others of its size.
    #[must_use]
    pub fn floats(name: &str, numbers: &[f32]) -> Self {
        let numbers = numbers.iter().map(|number| float(*number));
        Self::numbers(name, "FLOAT32", numbers.collect())
    }

    /// The answer of a server as it is: an object, or anything else as its `response`.
    #[must_use]
    pub fn response(value: Value) -> Self {
        let map = match value {
            Value::Object(fields) => fields,
            other => Map::from_iter([("response".to_owned(), other)]),
        };
        Self::map("response", map)
    }

    /// An object. A model inside Edgewit may give it no name.
    #[must_use]
    pub fn map(name: &str, map: Map<String, Value>) -> Self {
        Self {
            name: name.to_owned(),
            data_type: None,
            shape: None,
            data: None,
            result: None,
            data_as_map: Some(map),
        }
    }
}

/// `number` with as few digits as it takes to tell it from others of its size.
#[must_use]
pub fn float(number: f32) -> Value {
    let written: Result<f64, _> = number.to_string().parse();
    written.map_or(Value::Null, Value::from)
}

/// The type of numbers that a path such as `$.embeddings.int8` leads to.
#[must_use]
pub fn data_type(path: &str) -> &'static str {
    let path = path.to_uppercase();
    let named = |name: &&&str| path.contains(&format!(".{name}"));
    NUMBERS.iter().find(named).copied().unwrap_or(NUMBERS[0])
}

/// What one request to the server brought.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub tensors: Vec<Tensor>,
    /// The status of a model server's answer.
    pub status: Option<u16>,
}

/// The answer of `_predict`.
#[must_use]
pub fn answer(outputs: &[Output]) -> Value {
    let results = outputs.iter().map(|output| {
        let mut result = Map::new();
        if !output.tensors.is_empty() {
            result.insert("output".to_owned(), json!(output.tensors));
        }
        if let Some(status) = output.status {
            result.insert("status_code".to_owned(), json!(status));
        }
        Value::Object(result)
    });
    json!({"inference_results": results.collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests;
