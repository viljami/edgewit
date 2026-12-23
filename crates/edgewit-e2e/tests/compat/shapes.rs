//! What the tests of `geo_shape` and `geo_polygon` share: an index of shapes, and the ids a query finds in it.

use std::fmt::Write as _;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{put_index, unique_name},
};

/// An index of one shard with the fields `properties` and `documents` by their ids.
pub async fn index<'a>(
    properties: Value,
    documents: impl IntoIterator<Item = (&'a str, Value)>,
) -> String {
    let name = unique_name("shapes");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for (id, document) in documents {
        let action = json!({"index": {"_id": id}});
        writeln!(lines, "{action}\n{document}").unwrap();
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The first cause of a refused request, and those behind it.
pub fn refusal(answer: &Value) -> String {
    let mut shown = Vec::new();
    let mut error = &answer["error"];
    while error.is_object() {
        shown.push(format!("{}: {}", error["type"], error["reason"]).replace('"', ""));
        error = &error["caused_by"];
    }
    shown.join(" <- ")
}

/// The ids of the hits of `query` in their order, and their score where they have one other than 0; or the error.
pub async fn found(index: &str, query: &Value) -> String {
    let path = format!("/{index}/_search?_source=false&size=500");
    let body = json!({ "query": query }).to_string();
    let (status, answer) = call("POST", &path, Some(&body)).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let cause = &answer["error"]["root_cause"][0];
        return format!("{status} {}: {}", cause["type"], cause["reason"]);
    };
    let mut shown: Vec<String> = hits
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap_or_default();
            match hit["_score"].as_f64() {
                Some(score) if score != 0.0 => format!("{id}^{score}"),
                _ => id.to_owned(),
            }
        })
        .collect();
    shown.sort_unstable();
    shown.join(" ")
}
