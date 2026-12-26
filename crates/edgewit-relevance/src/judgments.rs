//! Judgments: how relevant a document is to a query. Ratings are kept as the text that was sent, as OpenSearch does it.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::queries::Entry;

/// The ratings of documents for one query, by their ids.
pub type Ratings = HashMap<String, f64>;

/// The ratings that somebody made elsewhere, as the document of the judgment has them.
///
/// # Errors
///
/// Why they cannot be used, in OpenSearch's words.
pub fn imported(judged: &Value) -> Result<Vec<Value>, String> {
    let judged = judged
        .as_array()
        .ok_or("judgmentRatings must be a list of queries with their ratings.")?;
    judged.iter().map(query).collect()
}

fn query(judged: &Value) -> Result<Value, String> {
    let text = shown(&judged["query"]).ok_or("query of judgmentRatings must not be null")?;
    let ratings = judged["ratings"]
        .as_array()
        .ok_or_else(|| format!("queryText {text} must have a list of rating data."))?;
    let ratings: Vec<Value> = ratings
        .iter()
        .map(|rating| one(&text, rating))
        .collect::<Result<_, _>>()?;
    Ok(json!({"query": text, "ratings": ratings}))
}

fn one(text: &str, rating: &Value) -> Result<Value, String> {
    let id = rating["docId"].as_str().filter(|id| !id.is_empty());
    let id = id.ok_or_else(|| format!("docId for queryText {text} must not be null or empty"))?;
    let rating = shown(&rating["rating"])
        .ok_or_else(|| format!("rating for queryText {text} must not be null"))?;
    let number = rating.trim().parse::<f32>();
    if number.is_ok_and(f32::is_finite) {
        return Ok(json!({"docId": id, "rating": rating}));
    }
    Err(format!(
        "rating '{rating}' for queryText {text} must be a valid float"
    ))
}

/// A value as text, if there is one.
fn shown(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The ratings of all `judgments` by the text of their queries. A later judgment of the same document replaces the one
/// before it.
///
/// # Errors
///
/// A rating is no number, which somebody wrote to the index by hand.
pub fn by_query(judgments: &[Value]) -> Result<HashMap<String, Ratings>, String> {
    let mut found: HashMap<String, Ratings> = HashMap::new();
    let judged = judgments
        .iter()
        .filter_map(|judgment| judgment["judgmentRatings"].as_array());
    for judged in judged.flatten() {
        let (Some(text), Some(ratings)) = (judged["query"].as_str(), judged["ratings"].as_array())
        else {
            continue;
        };
        let known = found.entry(Entry::of_key(text).text).or_default();
        for rating in ratings {
            let (Some(id), Some(rating)) = (rating["docId"].as_str(), shown(&rating["rating"]))
            else {
                continue;
            };
            let number = rating.trim().parse::<f64>().ok();
            let number = number.filter(|number| number.is_finite()).ok_or_else(|| {
                format!(
                    "Invalid judgment rating [{rating}] for document [{id}]: rating must be a finite number"
                )
            })?;
            known.insert(id.to_owned(), number);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
