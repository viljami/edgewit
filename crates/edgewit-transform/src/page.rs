//! One page of a transform: the search that finds its buckets, and the documents it makes of them.

use std::collections::BTreeSet;

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use edgewit_core::murmur::murmur3;
use serde_json::{Map, Value, json};

use crate::{
    definition::{Definition, SCRIPTED},
    group::Group,
};

/// The name of the composite aggregation.
const NAME: &str = "transform";

/// How long a search may take. It must not end with a part of the documents.
const TIMEOUT: &str = "5m";

/// The name that the search gives the aggregation `name`, which may be `key` or `doc_count`: a bucket has these already.
fn asked(name: &str) -> String {
    format!("={name}")
}

/// The search for the `size` buckets after `after` among the documents that `query` finds, `with` the aggregations.
#[must_use]
pub fn search(
    transform: &Definition,
    query: &Value,
    size: u32,
    after: Option<&Value>,
    with: bool,
) -> Value {
    let sources: Vec<Value> = transform.groups.iter().map(Group::composite).collect();
    let mut buckets = json!({"composite": {"size": size, "sources": sources}});
    if let Some(after) = after {
        buckets["composite"]["after"] = after.clone();
    }
    if with && !transform.aggregations.is_empty() {
        let aggregations = transform.aggregations.iter();
        let named = aggregations.map(|(name, aggregation)| (asked(name), aggregation.clone()));
        buckets["aggregations"] = Value::Object(named.collect());
    }
    json!({
        "size": 0,
        "timeout": TIMEOUT,
        "track_total_hits": false,
        "query": query,
        "aggregations": {NAME: buckets},
    })
}

/// The buckets in `answer`, and the key to go on after; none after the last page.
#[must_use]
pub fn buckets(answer: &mut Value) -> (Vec<Value>, Option<Value>) {
    let mut found = answer["aggregations"][NAME].take();
    let after = found["after_key"].take();
    let buckets = match found["buckets"].take() {
        Value::Array(buckets) => buckets,
        _ => Vec::new(),
    };
    (buckets, Some(after).filter(|after| !after.is_null()))
}

/// How many documents of the source are in `bucket`.
#[must_use]
pub fn count(bucket: &Value) -> u64 {
    bucket["doc_count"].as_u64().unwrap_or(0)
}

/// The document of `bucket`. `dates` are the aggregations whose values are times. `id` is the transform's, which a
/// preview does not show.
#[must_use]
pub fn document(
    transform: &Definition,
    bucket: &Value,
    dates: &BTreeSet<String>,
    id: Option<&str>,
) -> Value {
    let mut document = Map::new();
    if let Some(id) = id {
        document.insert("transform._id".to_owned(), json!(id));
    }
    let count = count(bucket);
    document.insert("_doc_count".to_owned(), json!(count));
    document.insert("transform._doc_count".to_owned(), json!(count));
    for group in &transform.groups {
        let key = group.shown(&bucket["key"][&group.target]);
        document.insert(group.target.clone(), key);
    }
    for (name, aggregation) in &transform.aggregations {
        let answer = &bucket[asked(name)];
        let value = if aggregation.get(SCRIPTED).is_some() {
            answer["value"].clone()
        } else {
            value(answer, dates.contains(name))
        };
        document.insert(name.clone(), value);
    }
    Value::Object(document)
}

/// The id of the document of `bucket`: always the same one, so that the document is replaced.
#[must_use]
pub fn document_id(transform: &Definition, id: &str, bucket: &Value) -> String {
    let key: Vec<&Value> = transform
        .groups
        .iter()
        .map(|group| &bucket["key"][&group.target])
        .collect();
    let (high, low) = murmur3(json!([id, key]).to_string().as_bytes());
    let mut bytes = high.to_be_bytes().to_vec();
    bytes.extend(low.to_be_bytes());
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

/// The value that the target document has of the answer of an aggregation.
fn value(answer: &Value, is_date: bool) -> Value {
    match &answer["values"] {
        Value::Null => {}
        Value::Array(entries) => {
            let entries = entries.iter().map(|entry| {
                let percent = entry["key"].to_string();
                (percent, entry["value"].clone())
            });
            return Value::Object(entries.collect());
        }
        Value::Object(values) => {
            let numbers = values
                .iter()
                .filter(|(percent, _)| !percent.ends_with("_as_string"));
            let numbers = numbers.map(|(percent, value)| (percent.clone(), value.clone()));
            return Value::Object(numbers.collect());
        }
        other => return other.clone(),
    }
    // A count has a fraction too, as in OpenSearch.
    match answer["value"].as_f64() {
        Some(time) if is_date => whole(time),
        number => json!(number),
    }
}

/// `time` without its fraction, as a whole number.
fn whole(time: f64) -> Value {
    format!("{:.0}", time.trunc())
        .parse::<i64>()
        .map_or(Value::Null, |time| json!(time))
}

#[cfg(test)]
mod tests;
