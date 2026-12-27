//! A search's answer without the types that `typed_keys` puts in front of names. Only the request that asks for them
//! gets them: a result read later has plain names, as in OpenSearch.

use serde_json::{Map, Value};

/// `answer`, that of a search with `typed_keys`, with plain names.
#[must_use]
pub fn names(mut answer: Value) -> Value {
    for part in ["aggregations", "suggest"] {
        if let Some(Value::Object(results)) = answer.get_mut(part) {
            *results = level(std::mem::take(results));
        }
    }
    answer
}

/// The results in `fields` by their plain names, and what is in them. Every other field stays: none has a `#`.
fn level(fields: Map<String, Value>) -> Map<String, Value> {
    fields
        .into_iter()
        .map(|(key, value)| match (key.split_once('#'), value) {
            (Some((_, name)), Value::Object(result)) => (name.to_owned(), inner(result).into()),
            (Some((_, name)), other) => (name.to_owned(), other),
            (None, value) => (key, value),
        })
        .collect()
}

/// A result: those beside its own fields, and those in its buckets, which are a list or named by their keys.
fn inner(mut result: Map<String, Value>) -> Map<String, Value> {
    let buckets = match result.get_mut("buckets") {
        Some(Value::Array(buckets)) => buckets.iter_mut().collect(),
        Some(Value::Object(buckets)) => buckets.values_mut().collect(),
        _ => Vec::new(),
    };
    for bucket in buckets {
        if let Value::Object(fields) = bucket {
            *fields = level(std::mem::take(fields));
        }
    }
    level(result)
}

#[cfg(test)]
mod tests;
