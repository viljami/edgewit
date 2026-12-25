//! `wrapper`: a query as the Base64 of its JSON.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/wrapper/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

const ALL: &str = "eyJtYXRjaF9hbGwiOnsiYm9vc3QiOjMsIl9uYW1lIjoicSJ9fQ==";

#[tokio::test]
async fn wrapped_queries() {
    let name = unique_name("wrapped");
    put_index(
        &name,
        Some(&json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}})),
    )
    .await;
    call("PUT", &format!("/{name}/_doc/1?refresh=true"), Some("{}")).await;
    let mut out = Vec::new();
    for body in [
        json!({ "query": ALL }),
        json!({ "query": format!(" {ALL}") }),
        json!([]),
        json!({}),
        json!({ "other": ALL }),
        json!({ "query": ALL, "other": 1 }),
        // Nothing, `[1]`, `{}`, `{"nope":{}}` and two queries.
        json!({ "query": "" }),
        json!({ "query": "WzFd" }),
        json!({ "query": "e30=" }),
        json!({ "query": "eyJub3BlIjp7fX0=" }),
        json!({ "query": "eyJtYXRjaF9hbGwiOnt9LCJ4IjoxfQ==" }),
    ] {
        let search = json!({"query": {"wrapper": body}}).to_string();
        let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&search)).await;
        out.push(json!({
            "wrapper": body,
            "status": status.as_u16(),
            "hits": shown(&answer),
            "error": error(&answer),
        }));
    }
    for query in ["%", "a", "ab", "a=", "a bc", "ab=c"] {
        let search = json!({"query": {"wrapper": {"query": query}}}).to_string();
        let (_, answer) = call("POST", &format!("/{name}/_search"), Some(&search)).await;
        // The second line is a place in the request, which Edgewit leaves out.
        let reason = answer["error"]["reason"].as_str().unwrap();
        let first = reason.lines().next();
        out.push(json!([query, answer["error"]["type"], first]));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}

fn shown(answer: &Value) -> Vec<Value> {
    let hits = answer["hits"]["hits"].as_array();
    hits.into_iter()
        .flatten()
        .map(|hit| json!([hit["_score"], hit["matched_queries"]]))
        .collect()
}

fn error(answer: &Value) -> Value {
    let mut error = answer["error"].clone();
    if let Some(parts) = error.as_object_mut() {
        parts.remove("caused_by");
    }
    error
}
