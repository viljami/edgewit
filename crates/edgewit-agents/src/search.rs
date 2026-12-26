//! What the tools search for that read indices.

use edgewit_ml::Refusal;
use serde_json::{Value, json};

use crate::{Params, call::listed, is_on};

const INDEX: &str = "index";
const INPUT: &str = "input";
const QUERY: &str = "query";
const MODEL: &str = "model_id";
const FIELD: &str = "embedding_field";

/// How many documents a tool gives a model, and how many neighbors it looks at, unless it says so.
const DOCUMENTS: u32 = 2;
const NEIGHBORS: u32 = 10;

/// A search in an index.
#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    pub index: String,
    pub body: Value,
}

/// How a query finds texts that mean the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Means {
    Vectors,
    Words,
}

fn filled<'a>(params: &'a Params, name: &str) -> Option<&'a String> {
    params.get(name).filter(|value| !value.trim().is_empty())
}

/// The names in the parameter `name`: a list, or one name.
#[must_use]
pub fn names(params: &Params, name: &str) -> Vec<String> {
    filled(params, name)
        .map(|names| listed(names).unwrap_or_else(|| vec![names.trim().to_owned()]))
        .unwrap_or_default()
}

/// The error of a query that cannot be used.
#[must_use]
pub fn invalid(why: &str) -> Refusal {
    Refusal {
        kind: "parsing_exception",
        ..Refusal::bad(format!("ParsingException[Invalid query format]: {why}"))
    }
}

/// The search that `params` describe with `index` and `query`, or with both in `input`.
///
/// # Errors
///
/// One is missing, or the query is no JSON.
pub fn written(params: &Params) -> Result<Search, Refusal> {
    let input = match filled(params, INPUT) {
        Some(input) => serde_json::from_str(input).map_err(|err| {
            Refusal::bad(format!(
                "Invalid JSON format in input parameter. Expected valid JSON with 'index' and 'query' fields. Error: {err}"
            ))
        })?,
        None => Value::Null,
    };
    let text = |value: &Value| {
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
    };
    let inside = (input.get(INDEX), input.get(QUERY));
    let inside = match inside {
        (Some(index), Some(query)) => (Some(text(index)), Some(text(query))),
        _ => (None, None),
    };
    let other = |name: &str| filled(params, name).cloned();
    let index = inside.0.or_else(|| other(INDEX));
    let query = inside.1.or_else(|| other(QUERY));
    let (index, query) = match (index, query) {
        (Some(index), Some(query)) => (index, query),
        (index, query) => {
            let missing = match (index, query) {
                (None, None) => "both 'index' and 'query'",
                (None, _) => "'index'",
                _ => "'query'",
            };
            return Err(Refusal::bad(format!(
                "SearchIndexTool's two parameters: index and query are required and should be in valid format. \
                 Missing: {missing}"
            )));
        }
    };
    let body = serde_json::from_str(&query).map_err(|err| invalid(&err.to_string()))?;
    Ok(Search { index, body })
}

/// The search for texts that mean the same as the `input` of `asked`, for a tool that was `made` with an index, a field
/// and a model.
///
/// # Errors
///
/// Something is missing, or is no number.
pub fn meaning(means: Means, made: &Params, asked: &Params) -> Result<Search, Refusal> {
    let input = filled(asked, INPUT)
        .ok_or_else(|| Refusal::bad(format!("[{INPUT}] is null or empty, can not process it.")))?;
    let (Some(field), Some(model)) = (filled(made, FIELD), filled(made, MODEL)) else {
        return Err(Refusal::bad(format!(
            "Parameter [{FIELD}] and [{MODEL}] can not be null or empty."
        )));
    };
    let index = filled(asked, INDEX).or_else(|| filled(made, INDEX));
    let index = index.ok_or_else(|| Refusal::bad(format!("[{INDEX}] is missing")))?;
    let number = |name: &str, otherwise: u32| {
        made.get(name).map_or(Ok(otherwise), |text| {
            let number = text.trim().parse();
            number.map_err(|_| Refusal::bad(format!("[{name}] must be a number, but is [{text}]")))
        })
    };
    let mut wanted = json!({"query_text": input, "model_id": model});
    let kind = match means {
        Means::Vectors => {
            wanted["k"] = number("k", NEIGHBORS)?.into();
            "neural"
        }
        Means::Words => "neural_sparse",
    };
    let mut query = json!({kind: {field: wanted}});
    if let Some(path) = filled(made, "nested_path") {
        query = json!({"nested": {"path": path, "score_mode": "max", "query": query}});
    }
    let mut body = json!({"query": query, "size": number("doc_size", DOCUMENTS)?});
    let shown = names(made, "source_field");
    if !shown.is_empty() {
        body["_source"] = shown.into();
    }
    Ok(Search {
        index: index.clone(),
        body,
    })
}

/// How a tool that answers from documents finds them, with the model that it was `made` with.
///
/// # Errors
///
/// There is no such way.
pub fn for_answer(made: &Params) -> Result<(Means, Params), Refusal> {
    let means = match made.get("query_type").map(String::as_str) {
        None | Some("neural") => Means::Vectors,
        Some("neural_sparse") => Means::Words,
        _ => {
            return Err(Refusal::bad(
                "Failed to read queryType, please input neural_sparse or neural.",
            ));
        }
    };
    let mut made = made.clone();
    let model = made.get("embedding_model_id").cloned().unwrap_or_default();
    made.insert(MODEL.to_owned(), model);
    Ok((means, made))
}

/// Whether such a tool asks a model for the answer, and does not only give the documents.
#[must_use]
pub fn is_answered(made: &Params) -> bool {
    let name = "enable_content_generation";
    !made.contains_key(name) || is_on(made, name)
}

#[cfg(test)]
mod tests;
