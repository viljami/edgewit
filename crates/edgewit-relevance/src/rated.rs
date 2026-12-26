//! Judgments that a language model made: what their documents say about the documents that it rated and those that it
//! did not, and how people correct them.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::prompt::Scale;

/// What one query of a judgment says: the `ratings`, and which of the documents that were `sent` have none and `why`.
#[must_use]
pub fn query(
    key: &str,
    sent: &[String],
    ratings: &BTreeMap<String, f64>,
    why: Option<String>,
) -> Value {
    let rated = sent.iter().filter_map(|id| {
        let rating = ratings.get(id)?;
        Some(json!({"docId": id, "rating": format!("{rating:?}")}))
    });
    let mut query = json!({"query": key, "ratings": rated.collect::<Value>()});
    let failed = sent.iter().filter(|id| !ratings.contains_key(*id));
    let failed: Vec<Value> = failed.map(|id| json!({"docId": id})).collect();
    if !failed.is_empty() {
        query["failures"] = json!(failed);
    }
    if let Some(why) = why {
        query["failureReason"] = json!(why);
    }
    query
}

/// The objects of the list `name`.
fn objects<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name].as_array().map_or(&[], Vec::as_slice)
}

/// The queries of which documents have no rating, with the ids of those.
#[must_use]
pub fn failed(queries: &[Value]) -> Vec<(&str, Vec<String>)> {
    let failed = queries.iter().filter_map(|query| {
        let ids = objects(query, "failures").iter();
        let ids: Vec<String> = ids
            .filter_map(|failed| failed["docId"].as_str().map(str::to_owned))
            .collect();
        (!ids.is_empty()).then_some((query["query"].as_str()?, ids))
    });
    failed.collect()
}

/// Writes to the `metadata` of a judgment how many of its `queries` are done.
pub fn sum_up(metadata: &mut Value, queries: &[Value]) {
    let failed = failed(queries).len();
    metadata["totalQueries"] = json!(queries.len());
    metadata["successfulQueries"] = json!(queries.len() - failed);
    metadata["failedQueries"] = json!(failed);
    let why = queries.iter().rev().find_map(|query| {
        let why = &query["failureReason"];
        (!why.is_null()).then_some(why)
    });
    if failed == 0 {
        if let Some(metadata) = metadata.as_object_mut() {
            metadata.remove("lastFailureReason");
        }
    } else if let Some(why) = why {
        metadata["lastFailureReason"] = why.clone();
    }
}

/// Puts what the model said the second time, for the documents that had failed, into the `queries` of a judgment.
pub fn retried(queries: &mut [Value], again: Vec<Value>) {
    for mut new in again {
        let same = queries
            .iter_mut()
            .find(|query| query["query"] == new["query"]);
        let Some(query) = same.and_then(Value::as_object_mut) else {
            continue;
        };
        let more = new["ratings"].take();
        if let (Some(Value::Array(ratings)), Value::Array(more)) = (query.get_mut("ratings"), more)
        {
            ratings.extend(more);
        }
        for name in ["failures", "failureReason"] {
            query.remove(name);
            if let Some(value) = new.get_mut(name) {
                query.insert(name.into(), value.take());
            }
        }
    }
}

/// The most ratings that one request corrects.
const MOST: usize = 1000;

/// A rating that somebody corrects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correction {
    query: String,
    id: String,
    rating: String,
}

impl Correction {
    /// The corrections in `given`, a list of queries with their ratings.
    ///
    /// # Errors
    ///
    /// Why they cannot be used, in OpenSearch's words.
    pub fn all(given: &Value) -> Result<Vec<Self>, String> {
        const SHAPE: &str = "expected a list of {query, ratings:[{docId, rating}]} objects";
        if given.is_null() {
            return Err("judgmentRatings is required".into());
        }
        let mut all = Vec::new();
        for query in given.as_array().ok_or(SHAPE)? {
            let query = query.as_object().ok_or(SHAPE)?;
            let ratings = match query.get("ratings") {
                None | Some(Value::Null) => {
                    return Err("each entry must have a ratings list".into());
                }
                Some(ratings) => ratings.as_array().ok_or(SHAPE)?,
            };
            for rating in ratings {
                let rating = rating.as_object().ok_or(SHAPE)?;
                let (query, id) = (text(query, "query"), text(rating, "docId"));
                let (Some(query), Some(id), Some(rating)) = (query, id, text(rating, "rating"))
                else {
                    return Err("each rating must have a query, docId and rating".into());
                };
                all.push(Self { query, id, rating });
            }
        }
        if all.is_empty() {
            return Err("at least one rating is required".into());
        }
        Ok(all)
    }

    /// Whether `corrections` can be ratings of any scale.
    ///
    /// # Errors
    ///
    /// Why they cannot, in OpenSearch's words.
    pub fn valid(corrections: &[Self]) -> Result<(), String> {
        let given = corrections.len();
        if given > MOST {
            return Err(format!(
                "at most {MOST} rating adjustments are allowed per request, got {given}"
            ));
        }
        let fits = |one: &&Self| (0.0..=1.0).contains(&one.number());
        match corrections.iter().find(|one| !fits(one)) {
            None => Ok(()),
            Some(Self { id, rating, .. }) => Err(format!(
                "rating '{rating}' for docId {id} must be a number between 0 and 1"
            )),
        }
    }

    /// The rating, not a number for what is none.
    fn number(&self) -> f64 {
        self.rating.trim().parse().unwrap_or(f64::NAN)
    }

    /// Whether the rating, which is valid, is one of `scale`.
    ///
    /// # Errors
    ///
    /// Why it is not, in OpenSearch's words.
    pub fn check(&self, scale: Scale) -> Result<(), String> {
        if scale == Scale::Score || [0.0, 1.0].contains(&self.number()) {
            return Ok(());
        }
        let Self { id, rating, .. } = self;
        let scale = scale.name();
        Err(format!(
            "rating '{rating}' for docId {id} must be 0 or 1 for a {scale} judgment"
        ))
    }

    /// Corrects the `queries` of a judgment. A document that had no rating gets one.
    ///
    /// # Errors
    ///
    /// The judgment does not have the query (404) or the document (400).
    pub fn apply(self, queries: &mut [Value]) -> Result<(), (u16, String)> {
        let Self { query, id, rating } = self;
        let found = queries.iter_mut().find(|judged| judged["query"] == query);
        let Some(judged) = found else {
            return Err((404, format!("Query not found in judgment: {query}")));
        };
        let is_it = |rated: &Value| rated["docId"] == id;
        let ratings = judged["ratings"].as_array_mut();
        if let Some(rated) = ratings.and_then(|ratings| ratings.iter_mut().find(|one| is_it(one))) {
            rated["rating"] = json!(rating);
            return Ok(());
        }
        let mut failures = objects(judged, "failures").to_vec();
        let before = failures.len();
        failures.retain(|failed| !is_it(failed));
        if failures.len() == before {
            let why = format!("Document {id} is not part of query [{query}] in this judgment");
            return Err((400, why));
        }
        if let Some(judged) = judged.as_object_mut() {
            judged.remove("failures");
            if !failures.is_empty() {
                judged.insert("failures".into(), json!(failures));
            }
        }
        if let Some(ratings) = judged["ratings"].as_array_mut() {
            ratings.push(json!({"docId": id, "rating": rating}));
        }
        Ok(())
    }
}

/// The value `name` as text, unless it is blank.
fn text(fields: &Map<String, Value>, name: &str) -> Option<String> {
    let text = match fields.get(name)? {
        Value::Null => return None,
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests;
