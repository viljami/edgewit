//! `_plugins/_search_relevance`: how good the hits of searches are, and `_plugins/ubi`, what people searched and clicked.
//! <https://docs.opensearch.org/3.10/search-plugins/search-relevance/using-search-relevance-workbench/>

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::{
    call::{call, ok},
    index::{put_index, unique_name},
};

mod experiments;
mod rated;
mod refused;
mod ubi;
mod written;

const API: &str = "/_plugins/_search_relevance";

/// How long the plugin may need for its indices and for an experiment.
const PATIENCE: Duration = Duration::from_secs(30);

/// Creates an index of its own with `properties` and puts `documents` in it, whose ids count from 1.
async fn filled(prefix: &str, properties: &Value, documents: &[Value]) -> String {
    let index = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0}, "mappings": {"properties": properties},
    });
    let made = put_index(&index, Some(&body)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let lines = documents
        .iter()
        .enumerate()
        .map(|(at, document)| format!("{{\"index\":{{\"_id\":\"{}\"}}}}\n{document}\n", at + 1));
    let lines: String = lines.collect();
    let path = format!("/{index}/_bulk?refresh=true");
    let written = ok("POST", &path, Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    index
}

/// Four things to buy.
async fn shop() -> String {
    let properties = json!({
        "name": {"type": "text"}, "brand": {"type": "keyword"}, "price": {"type": "double"}
    });
    let things = [
        json!({"name": "red shoe", "brand": "a", "price": 10}),
        json!({"name": "blue shoe", "brand": "b", "price": 20}),
        json!({"name": "red hat", "brand": "a", "price": 5}),
        json!({"name": "green hat for red heads", "brand": "c", "price": 7}),
    ];
    filled("srw-shop", &properties, &things).await
}

/// Sends a request to the plugin until it answers something else than a 500: that is its first answer while other tests
/// make its indices.
async fn asked(method: &str, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
    let body = body.map(Value::to_string);
    let path = format!("{API}{path}");
    let end = Instant::now() + PATIENCE;
    loop {
        let (status, answer) = call(method, &path, body.as_deref()).await;
        if status != StatusCode::INTERNAL_SERVER_ERROR || Instant::now() > end {
            return (status, answer);
        }
        sleep(Duration::from_millis(200)).await;
    }
}

/// Writes something, whose id is in the `field` of the answer: the id.
async fn put(method: &str, path: &str, body: &Value, field: &str) -> String {
    let (status, answer) = asked(method, path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{method} {path} {body} -> {answer}");
    answer[field].as_str().expect("an id").to_owned()
}

async fn query_set(texts: &[&str]) -> String {
    let queries: Vec<Value> = texts
        .iter()
        .map(|text| json!({"queryText": text}))
        .collect();
    let set = json!({"name": "words", "querySetQueries": queries});
    put("PUT", "/query_sets", &set, "query_set_id").await
}

/// A search configuration for the search `query`.
async fn configuration(index: &str, query: &str) -> String {
    let body = json!({"name": "search", "index": index, "query": query});
    let id = "search_configuration_id";
    put("PUT", "/search_configurations", &body, id).await
}

/// The document of something that was written, once the plugin is done with it.
async fn done(path: &str) -> Value {
    let end = Instant::now() + PATIENCE;
    loop {
        let (status, found) = asked("GET", path, None).await;
        let document = &found["hits"]["hits"][0]["_source"];
        if status == StatusCode::OK && document["status"] != "PROCESSING" {
            return document.clone();
        }
        assert!(Instant::now() < end, "{path} takes too long: {found}");
        sleep(Duration::from_millis(100)).await;
    }
}

/// `value` with the ids in `names` replaced by their names, and without other ids and times.
fn shown(value: &Value, names: &[(&String, &str)]) -> Value {
    match value {
        Value::String(text) => match names.iter().find(|(id, _)| *id == text) {
            Some((_, name)) => json!(format!("[{name}]")),
            None if is_uuid(text) => json!("[uuid]"),
            None if text.starts_with("POINTWISE_") || text.starts_with("PAIRWISE_") => {
                // A name that OpenSearch gives ends with the start of an id.
                json!(text.split('-').next())
            }
            None => value.clone(),
        },
        Value::Array(values) => values.iter().map(|value| shown(value, names)).collect(),
        Value::Object(fields) => {
            let fields = fields.iter().map(|(name, value)| {
                let is_time = ["timestamp", "took"].contains(&name.as_str());
                let value = if is_time {
                    json!("[time]")
                } else {
                    shown(value, names)
                };
                (name.clone(), value)
            });
            Value::Object(fields.collect())
        }
        other => other.clone(),
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text
            .chars()
            .all(|char| char.is_ascii_hexdigit() || char == '-')
}
