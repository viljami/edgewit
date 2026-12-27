//! The built-in `post_process_function`s: they read numbers from the answer of a service.

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    jsonpath::Path,
    tensor::{Tensor, data_type},
};

/// Each function, and where in the answer it looks.
const FUNCTIONS: &[(&str, &str, Function)] = &[
    ("openai.embedding", "$.data[*].embedding", Function::Lists),
    ("cohere.embedding", "$.embeddings", Function::Lists),
    (
        "cohere_v2.embedding.float",
        "$.embeddings.float",
        Function::Lists,
    ),
    (
        "cohere_v2.embedding.int8",
        "$.embeddings.int8",
        Function::Lists,
    ),
    (
        "cohere_v2.embedding.uint8",
        "$.embeddings.uint8",
        Function::Lists,
    ),
    (
        "cohere_v2.embedding.binary",
        "$.embeddings.binary",
        Function::Lists,
    ),
    (
        "cohere_v2.embedding.ubinary",
        "$.embeddings.ubinary",
        Function::Lists,
    ),
    ("default.embedding", "$[*]", Function::Lists),
    ("bedrock.embedding", "$.embedding", Function::List),
    (
        "bedrock_v2.embedding.float",
        "$.embeddingsByType.float",
        Function::List,
    ),
    (
        "bedrock_v2.embedding.binary",
        "$.embeddingsByType.binary",
        Function::List,
    ),
    (
        "bedrock.nova.embedding",
        "$.embeddings[*].embedding",
        Function::Lists,
    ),
    (
        "cohere.rerank",
        "$.results",
        Function::Scores("relevance_score"),
    ),
    (
        "bedrock.rerank",
        "$.results",
        Function::Scores("relevanceScore"),
    ),
    (
        "default.rerank",
        "$[*]",
        Function::Scores("relevance_score"),
    ),
    ("mlcommons.passthrough", "$", Function::Passed),
];

#[derive(Debug, Clone, Copy)]
enum Function {
    /// A list of numbers for each text.
    Lists,
    /// One list of numbers.
    List,
    /// The place and the score of each text; the score is in this field.
    Scores(&'static str),
    /// The answer of another `_predict`.
    Passed,
}

fn function(name: &str) -> Option<(&'static str, Function)> {
    let name = name.strip_prefix("connector.post_process.")?;
    let found = FUNCTIONS.iter().find(|(known, ..)| *known == name)?;
    Some((found.1, found.2))
}

/// Whether there is a function with this name.
#[must_use]
pub fn is_known(name: &str) -> bool {
    function(name).is_some()
}

/// What the function `name` reads from `answer`, looking where `filter` says, or else where the service has it.
///
/// # Errors
///
/// The answer has nothing there, or something else.
pub fn run(name: &str, filter: Option<&str>, answer: &Value) -> Result<Vec<Tensor>, Refusal> {
    let (path, function) = function(name)
        .ok_or_else(|| Refusal::bad(format!("There is no post_process_function [{name}]")))?;
    let written = filter
        .filter(|path| !path.trim().is_empty())
        .unwrap_or(path);
    let path = Path::parse(written)?;
    let found = path.read(answer).ok_or_else(|| Refusal {
        cause: Some((
            "path_not_found_exception",
            format!("No results for path: {path}"),
        )),
        ..Refusal::new(
            500,
            "m_l_exception",
            format!("The answer of the model server has no {path}"),
        )
    })?;
    let numbers = data_type(written);
    match function {
        Function::Lists => lists(found, numbers),
        Function::List => {
            let Value::Array(list) = found else {
                return Err(no_list());
            };
            Ok(vec![embedding(list, numbers)?])
        }
        Function::Scores(field) => scores(&found, field),
        Function::Passed => Ok(passed(found)),
    }
}

fn no_list() -> Refusal {
    Refusal::bad("Post process function input is not a List.")
}

fn lists(found: Value, numbers: &str) -> Result<Vec<Tensor>, Refusal> {
    let Value::Array(lists) = found else {
        return Err(no_list());
    };
    let lists = lists.into_iter().map(|list| match list {
        Value::Array(list) if !list.is_empty() => embedding(list, numbers),
        _ => Err(Refusal::bad(
            "The embedding should be a non-empty List containing List of Float values.",
        )),
    });
    lists.collect()
}

fn embedding(list: Vec<Value>, numbers: &str) -> Result<Tensor, Refusal> {
    if list.iter().all(Value::is_number) {
        return Ok(Tensor::numbers("sentence_embedding", numbers, list));
    }
    Err(Refusal::bad(
        "The embedding should be a non-empty List containing Float values.",
    ))
}

/// A score for each text, in the order of the texts.
fn scores(found: &Value, field: &str) -> Result<Vec<Tensor>, Refusal> {
    let results = found.as_array().ok_or_else(no_list)?;
    let mut scores = vec![Value::Null; results.len()];
    for result in results {
        let place = result
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|at| usize::try_from(at).ok());
        let score = result.get(field).filter(|score| score.is_number());
        let (Some(place), Some(score)) = (place, score) else {
            return Err(Refusal::bad(format!(
                "The rerank result should contain index and {field}."
            )));
        };
        // A service that answers only with the best names places beyond the length of its list.
        if place >= scores.len() {
            return Err(Refusal::bad(format!(
                "Index {place} out of bounds for length {}",
                scores.len()
            )));
        }
        scores[place] = json!(score.as_f64());
    }
    let tensors = scores.into_iter();
    Ok(tensors
        .map(|score| Tensor::numbers("similarity", "FLOAT32", vec![score]))
        .collect())
}

fn passed(found: Value) -> Vec<Tensor> {
    let Some(results) = found.get("inference_results").and_then(Value::as_array) else {
        return vec![Tensor::response(found)];
    };
    let outputs = results
        .iter()
        .filter_map(|result| result.get("output")?.as_array())
        .flatten()
        .filter_map(Value::as_object)
        .filter(|output| !output.is_empty());
    outputs.map(tensor).collect()
}

fn tensor(output: &Map<String, Value>) -> Tensor {
    let text = |name: &str| output.get(name)?.as_str().map(str::to_owned);
    let shape = output.get("shape").and_then(Value::as_array);
    Tensor {
        name: text("name").unwrap_or_else(|| "output".to_owned()),
        data_type: text("data_type"),
        shape: shape.map(|shape| {
            let sizes = shape.iter().filter_map(Value::as_u64);
            sizes
                .filter_map(|size| usize::try_from(size).ok())
                .collect()
        }),
        data: output.get("data").and_then(Value::as_array).cloned(),
        result: text("result"),
        data_as_map: output.get("dataAsMap").and_then(Value::as_object).cloned(),
    }
}

#[cfg(test)]
mod tests;
