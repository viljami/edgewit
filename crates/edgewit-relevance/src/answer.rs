//! What a language model answered when it was asked to rate documents. Models do not always keep to the form that they
//! were asked for, so the ratings are also found within other text.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::prompt::Scale;

/// The text that a model said, in `data`, the `dataAsMap` of its connector.
///
/// # Errors
///
/// There is none, in OpenSearch's words.
pub fn said(data: &Value) -> Result<&str, String> {
    let said = data["response"]
        .as_str()
        .or_else(|| data["choices"][0]["message"]["content"].as_str());
    said.ok_or_else(|| {
        let names = data.as_object().into_iter().flatten();
        let names: Vec<&str> = names.map(|(name, _)| name.as_str()).collect();
        format!(
            "Unrecognised model response shape; expected a top-level \"response\" string set by the connector \
             blueprint's post_process_function, but the response contained these fields instead: [{}]",
            names.join(", ")
        )
    })
}

/// The ratings in what a model `said`, by the ids of the documents.
///
/// # Errors
///
/// A rating is not one of `scale`, in OpenSearch's words.
pub fn ratings(said: &str, scale: Scale) -> Result<BTreeMap<String, f64>, String> {
    let mut ratings = BTreeMap::new();
    for rated in list(said) {
        let id = match &rated["id"] {
            Value::String(id) => id.clone(),
            Value::Null => return Err("Missing id field in LLM response.".into()),
            id => id.to_string(),
        };
        ratings.insert(id, score(&rated["rating_score"], scale)?);
    }
    Ok(ratings)
}

fn score(score: &Value, scale: Scale) -> Result<f64, String> {
    match (scale, score) {
        (_, Value::Null) => Err(
            "Missing rating_score field in LLM response. Ensure the prompt template asks the LLM to return JSON with \
             'rating_score' field."
                .into(),
        ),
        (Scale::Binary, Value::String(text)) if text == "RELEVANT" => Ok(1.0),
        (Scale::Binary, Value::String(text)) if text == "IRRELEVANT" => Ok(0.0),
        (Scale::Binary, _) => Err(format!(
            "Invalid binary rating value: {score}. Expected RELEVANT or IRRELEVANT"
        )),
        (Scale::Score, _) => score.as_f64().ok_or_else(|| {
            format!("Invalid rating_score type for SCORE0_1. Expected Number. Value: {score}")
        }),
    }
}

/// The list of ratings in `text`: all of it, or the first JSON value in it that is one or has one.
fn list(text: &str) -> Vec<Value> {
    let text = text.trim();
    if let Ok(whole) = serde_json::from_str(text) {
        return within(whole).unwrap_or_default();
    }
    let starts = text.match_indices(['{', '[']);
    let mut found = starts.filter_map(|(start, _)| {
        let mut values = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
        within(values.next()?.ok()?)
    });
    found.next().unwrap_or_default()
}

/// The ratings that `value` is or has. One alone counts, too.
fn within(mut value: Value) -> Option<Vec<Value>> {
    if let Some(Value::Array(ratings)) = value.get_mut("ratings").map(Value::take) {
        return Some(ratings);
    }
    match value {
        Value::Array(ratings) if ratings.iter().any(Value::is_object) => Some(ratings),
        Value::Object(rating) if rating.contains_key("rating_score") => {
            Some(vec![Value::Object(rating)])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
