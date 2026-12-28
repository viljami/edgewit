//! The errors of a query that names a document of another index, when that index is missing or closed: OpenSearch says
//! which index it is, as for a request on that index itself.

use insta::assert_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// `error` with the index it names, and the same of the errors in it; `name` replaces the names that differ.
fn shown(error: &Value, name: &impl Fn(&str) -> String) -> Value {
    let mut shown = json!({});
    for field in ["type", "reason", "index", "resource.type", "resource.id"] {
        if let Some(text) = error[field].as_str() {
            shown[field] = name(text).into();
        }
    }
    if let Some(uuid) = error["index_uuid"].as_str() {
        let uuid = if uuid == "_na_" { uuid } else { "[uuid]" };
        shown["index_uuid"] = uuid.into();
    }
    if let Some(root) = error["root_cause"].get(0) {
        shown["root_cause"] = self::shown(root, name);
    }
    if let Some(shard) = error["failed_shards"].get(0) {
        shown["failed_shard"] = self::shown(&shard["reason"], name);
    }
    if error["caused_by"].is_object() {
        shown["caused_by"] = self::shown(&error["caused_by"], name);
    }
    shown
}

#[rstest]
#[case::terms("terms", |index: &str| json!({"terms": {"n": {"index": index, "id": "1", "path": "n"}}}))]
#[case::terms_of_a_query("terms_of_a_query", |index: &str| json!({"terms": {"n": {
    "index": index, "query": {"match_all": {}}, "path": "n"
}}}))]
#[case::shape("shape", |index: &str| json!({"geo_shape": {"s": {"indexed_shape": {
    "index": index, "id": "1", "path": "s"
}}}}))]
#[case::percolate("percolate", |index: &str| json!({"percolate": {"field": "q", "index": index, "id": "1"}}))]
#[case::alike("alike", |index: &str| json!({"more_like_this": {
    "fields": ["t"], "like": [{"_index": index, "_id": "1"}]
}}))]
#[tokio::test]
async fn the_error_names_the_index_of_the_document(
    #[case] case: &str,
    #[case] query: fn(&str) -> Value,
) {
    let [searched, closed, missing] = ["searched", "closed", "missing"].map(unique_name);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "n": {"type": "integer"}, "t": {"type": "text"}, "s": {"type": "geo_shape"},
            "q": {"type": "percolator"}
        }}
    });
    put_index(&searched, Some(&body)).await;
    put_index(&closed, Some(&body)).await;
    ok("POST", &format!("/{closed}/_close"), None).await;
    let name = |text: &str| {
        text.replace(&searched, "[searched]")
            .replace(&closed, "[closed]")
            .replace(&missing, "[missing]")
    };

    let mut lines = Vec::new();
    for index in [&missing, &closed] {
        let request = json!({"query": query(index)}).to_string();
        let path = format!("/{searched}/_search");
        let (status, answer) = call("POST", &path, Some(&request)).await;
        let error = shown(&answer["error"], &name);
        lines.push(format!("{} {status}\n{error:#}", name(index)));
    }

    delete_index_quietly(&searched).await;
    delete_index_quietly(&closed).await;
    assert_snapshot!(
        format!("the_error_names_the_index@{case}"),
        lines.join("\n\n")
    );
}

/// Unlike `_mget`, which tells the error of each document.
#[tokio::test]
async fn a_closed_index_fails_the_words_of_every_document() {
    let [open, closed] = ["open", "closed"].map(unique_name);
    for index in [&open, &closed] {
        put_index(index, None).await;
        let path = format!("/{index}/_doc/1?refresh=true");
        call("PUT", &path, Some(r#"{"t": "a"}"#)).await;
    }
    ok("POST", &format!("/{closed}/_close"), None).await;
    let documents = json!({"docs": [{"_index": open, "_id": "1"}, {"_index": closed, "_id": "1"}]});
    let documents = documents.to_string();

    let (status, words) = call("POST", "/_mtermvectors", Some(&documents)).await;
    let read = ok("POST", "/_mget", Some(&documents)).await;

    delete_index_quietly(&open).await;
    delete_index_quietly(&closed).await;
    let error = |error: &Value| (error["type"].clone(), error["index"].clone());
    let expected = (json!("index_closed_exception"), json!(closed));
    assert_eq!(status, 400, "{words}");
    assert_eq!(error(&words["error"]), expected, "{words}");
    assert_eq!(read["docs"][0]["found"], true, "{read}");
    assert_eq!(error(&read["docs"][1]["error"]), expected, "{read}");
}
