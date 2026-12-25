//! Queries that OpenSearch 3.10.1 refuses: the whole error, with every cause, of `_validate/query` and of `_search`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>

use std::collections::BTreeMap;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its queries against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/refused.json");

/// An index for the queries of [`LIST`], and each of their bodies with its error.
async fn index() -> (String, Vec<(String, String)>) {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    let name = unique_name("refused-queries");
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    let body = json!({"settings": settings, "mappings": list["mappings"]});
    put_index(&name, Some(&body)).await;
    (
        name,
        serde_json::from_value(list["refused"].take()).unwrap(),
    )
}

#[tokio::test]
async fn validated() {
    let (name, refused) = index().await;
    let path = format!("/{name}/_validate/query?explain=true");
    for (body, expected) in &refused {
        let answer = ok("POST", &path, Some(body)).await;
        assert_eq!(answer["valid"], false, "{body}");
        let shown = match &answer["explanations"][0] {
            Value::Null => answer["error"].as_str().unwrap(),
            // After `[<index>/<uuid>] `.
            explained => {
                let shown = explained["error"].as_str().unwrap();
                shown.split_once(' ').unwrap().1
            }
        };
        assert_eq!(shown, expected, "{body}");
    }
    delete_index_quietly(&name).await;
}

/// What each error of an answer says: its type, reason, place and more, without the names of the index and the node.
fn told(error: &Value) -> Value {
    match error {
        Value::Object(parts) => parts
            .iter()
            .filter(|(name, _)| !["index", "index_uuid", "failed_shards"].contains(&name.as_str()))
            .map(|(name, part)| (name.clone(), told(part)))
            .collect(),
        Value::Array(parts) => parts.iter().map(told).collect(),
        _ => error.clone(),
    }
}

#[tokio::test]
async fn searched() {
    let (name, refused) = index().await;
    let mut answers = BTreeMap::new();
    for (body, _) in &refused {
        let (status, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;
        let error = &answer["error"];
        let failed = error["failed_shards"].as_array().into_iter().flatten();
        let failed: Vec<Value> = failed.map(|shard| told(&shard["reason"])).collect();
        let line = json!([status.as_u16(), told(error), failed]).to_string();
        answers.insert(body, line.replace(&name, "{index}"));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(answers);
}

/// A clause that is `null` asks for nothing, so it is no error.
#[tokio::test]
async fn a_clause_without_a_query() {
    let (name, _) = index().await;
    let document = json!({"k": "a"}).to_string();
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, _) = call("PUT", &path, Some(&document)).await;
    assert_eq!(status.as_u16(), 201);
    let clauses = json!({"must": null, "filter": {"term": {"k": "a"}}, "must_not": null});
    let body = json!({"query": {"bool": clauses}}).to_string();
    let answer = ok("POST", &format!("/{name}/_count"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(answer["count"], 1);
}
