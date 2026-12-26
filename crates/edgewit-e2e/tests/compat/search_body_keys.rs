//! Values of the keys that belong to a search body itself, and of queries: numbers, flags, and what takes neither.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its reading of the bodies against the same list.
const KEYS: &str = include_str!("../../../edgewit-core/src/search/request/own.json");
const QUERIES: &str = include_str!("../../../edgewit-core/src/search/query/read.json");

fn told(error: &Value) -> String {
    let place = error
        .get("line")
        .map_or_else(String::new, |line| format!("@{line}:{}", error["col"]));
    let reason = error["reason"].as_str().unwrap();
    // OpenSearch's JSON parser goes on with the byte that it is at.
    let reason = reason.split("\n at [Source").next().unwrap();
    let told = format!("{}{place} {reason}", error["type"].as_str().unwrap());
    match error.get("caused_by") {
        Some(cause) => format!("{told} <- {}", self::told(cause)),
        None => told,
    }
}

fn answered(answer: &Value) -> String {
    let error = &answer["error"];
    match error.pointer("/failed_shards/0/reason") {
        Some(reason) => format!("shard {}", told(reason)),
        None if error.is_object() => told(error),
        None => "ok".to_owned(),
    }
}

#[rstest]
#[case::keys(KEYS)]
#[case::queries(QUERIES)]
#[tokio::test]
async fn a_body_is_read_as_listed(#[case] list: &str) {
    let name = unique_name("search-body-keys");
    let fields = json!({"n": {"type": "long"}, "t": {"type": "text"}});
    put_index(&name, Some(&json!({"mappings": {"properties": fields}}))).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(r#"{"n": 1, "t": "a"}"#)).await;
    assert_eq!(status, 201, "{answer}");
    let list: Vec<[String; 2]> = serde_json::from_str(list).unwrap();
    let mut others = Vec::new();
    for [body, expected] in &list {
        let body = body.replace("<index>", &name);
        let (_, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found = answered(&answer);
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}
