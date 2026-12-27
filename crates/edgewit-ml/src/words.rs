//! The words that a sparse model finds in texts, each with how much it says: what it is asked, and what it answers.

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{list, object, text, written},
    tensor::{Output, Tensor, float},
};

/// What a model has to answer.
const FORM: &str = "Ensure the model returns: {\"response\": [{\"token\": weight, ...}, ...]}. For remote models, check the \
                    connector's post_process_function.";

/// A call of a model inside Edgewit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub texts: Vec<String>,
    /// Whether words are called by the numbers that the model has for them.
    pub is_by_id: bool,
}

impl Call {
    /// The call that `body` describes.
    ///
    /// # Errors
    ///
    /// It has no texts, or wants words in a form that there is not.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "predict")?;
        let texts = list(fields, "text_docs")?.unwrap_or_default();
        if texts.is_empty() {
            return Err(Refusal::bad("Empty text docs"));
        }
        let format = match fields.get("parameters").filter(|value| !value.is_null()) {
            Some(parameters) => text(object(parameters, "parameters")?, "sparse_embedding_format")?,
            None => None,
        };
        let is_by_id = match format.map(|name| name.to_uppercase()).as_deref() {
            None | Some("WORD") => false,
            Some("TOKEN_ID") => true,
            Some(other) => {
                return Err(Refusal::bad(format!(
                    "[sparse_embedding_format] is [word] or [token_id], not [{other}]"
                )));
            }
        };
        Ok(Self {
            texts: texts.iter().map(written).collect(),
            is_by_id,
        })
    }
}

/// The part of the answer for one text with `words`, by a model that calls it `name`.
#[must_use]
pub fn output(name: &str, words: Vec<(String, f32)>) -> Output {
    let words = words
        .into_iter()
        .map(|(word, weight)| (word, float(weight)));
    let words: Map<_, _> = words.collect();
    let map = Map::from_iter([("response".to_owned(), json!([words]))]);
    Output {
        tensors: vec![Tensor::map(name, map)],
        status: None,
    }
}

/// The words of each text in `answer`, the `dataAsMap` of a model's answer.
///
/// # Errors
///
/// OpenSearch's reasons for another form.
pub fn of(answer: Option<&Map<String, Value>>) -> Result<Vec<Map<String, Value>>, Refusal> {
    let Some(answer) = answer else {
        return Err(Refusal::bad(
            "The inference result can not be null or empty.",
        ));
    };
    let Some(response) = answer.get("response") else {
        return Err(Refusal::bad(format!(
            "The model response is missing the required 'response' key. {FORM}"
        )));
    };
    let Some(texts) = response.as_array() else {
        return Err(Refusal::bad(format!(
            "The model 'response' field must be a list of token-weight maps, but got: {}. {FORM}",
            java_name(response)
        )));
    };
    texts.iter().map(one).collect()
}

fn one(words: &Value) -> Result<Map<String, Value>, Refusal> {
    let Some(words) = words.as_object() else {
        return Err(Refusal::bad(format!(
            "Each element in the model 'response' must be a token-weight map, but got: {}. {FORM}",
            java_name(words)
        )));
    };
    if words.values().all(Value::is_number) {
        return Ok(words.clone());
    }
    Err(Refusal::bad(format!(
        "The model token-weight map must have String keys and numeric values. {FORM}"
    )))
}

/// What Java calls the class of `value`.
fn java_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "Boolean",
        Value::Number(number) if number.is_f64() => "Double",
        Value::Number(_) => "Integer",
        Value::String(_) => "String",
        Value::Array(_) => "ArrayList",
        Value::Object(_) => "LinkedTreeMap",
    }
}

#[cfg(test)]
mod tests;
