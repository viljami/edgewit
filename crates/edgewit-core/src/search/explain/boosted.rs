//! A boost of a compound query in the explanations of its clauses. Lucene hands the boost down, so each clause is
//! explained with it and the parts add up to the whole.

use num_traits::AsPrimitive;
use serde_json::{Value, json};
use tantivy::query::Explanation;

use crate::search::{describe::java_float, sort::score_value};

/// `explanation`, whose value has `boost` in it while its details have not. It is said as tantivy does, and
/// [`super::tree`] hands the boost down.
pub fn explained(explanation: Explanation, boost: f32) -> Explanation {
    if boost.to_bits() == 1.0_f32.to_bits() {
        return explanation;
    }
    let said = format!("Boost x{boost} of ...");
    let mut boosted = Explanation::new_with_string(said, explanation.value());
    boosted.add_detail(explanation);
    boosted
}

/// The boost that `description` says, as [`explained`] does.
pub fn of(description: &str) -> Option<f32> {
    let boost = description.strip_prefix("Boost x")?;
    boost.strip_suffix(" of ...")?.parse().ok()
}

/// The explanation `node` with `boost` in it and in its clauses.
pub fn hand_down(mut node: Value, boost: f32) -> Value {
    let score = node["value"].as_f64().unwrap_or_default();
    let score: f32 = score.as_();
    node["value"] = score_value(score * boost);
    let description = node["description"].as_str().unwrap_or_default();
    let is_score = description.starts_with("score(");
    let is_compound = [
        "weight(",
        "sum of:",
        "max of:",
        "max plus ",
        "Score based on ",
    ]
    .iter()
    .any(|start| description.starts_with(start));
    if let Some(name) = with_boost(description, score * boost, &node["details"]) {
        node["description"] = name.into();
    }
    let Some(details) = node["details"].as_array_mut() else {
        return node;
    };
    if is_compound {
        for detail in details {
            *detail = hand_down(detail.take(), boost);
        }
    } else if is_score {
        let given = details.iter_mut().find(|detail| {
            let what = detail["description"].as_str();
            what.is_some_and(|what| what.starts_with("boost"))
        });
        match given {
            Some(given) => *given = hand_down(given.take(), boost),
            None => details.insert(
                0,
                json!({"value": score_value(boost), "description": "boost", "details": []}),
            ),
        }
    }
    node
}

/// What a clause without `details` is called, whose query is its `description` and whose `score` is its boost.
fn with_boost(description: &str, score: f32, details: &Value) -> Option<String> {
    let is_query = description.contains(':') && !description.starts_with("A match");
    if !is_query
        || details
            .as_array()
            .is_some_and(|details| !details.is_empty())
    {
        return None;
    }
    let name = match description.rsplit_once('^') {
        Some((name, boost)) if boost.parse::<f32>().is_ok() => name,
        _ => description,
    };
    Some(if score.to_bits() == 1.0_f32.to_bits() {
        name.to_owned()
    } else {
        format!("{name}^{}", java_float(score))
    })
}

#[cfg(test)]
mod tests;
