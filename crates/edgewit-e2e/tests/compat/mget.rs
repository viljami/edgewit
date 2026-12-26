//! `GET` and `POST /_mget` and `/{index}/_mget`: OpenSearch's multi-get API.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/multi-get/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index holding documents `1` and `2`, not refreshed: a multi-get reads in real time.
async fn index_with_two_documents(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {
            "a": {"type": "long"},
            "b": {"properties": {"c": {"type": "long"}, "d": {"type": "long"}}},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for (id, source) in [("1", r#"{"a":1,"b":{"c":2,"d":3}}"#), ("2", r#"{"a":2}"#)] {
        let (status, answer) = call("PUT", &format!("/{name}/_doc/{id}"), Some(source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    name
}

#[tokio::test]
async fn mget_answers_each_document_found_missing_or_failed() {
    let name = index_with_two_documents("mget-items").await;
    let missing_index = unique_name("mget-no-such-index");
    let body = json!({"docs": [
        {"_index": name, "_id": "1"},
        {"_index": name, "_id": "nope"},
        {"_index": missing_index, "_id": "1"},
        {"_index": name, "_id": "2", "_source": false},
    ]});

    let answer = ok("POST", "/_mget", Some(&body.to_string())).await;

    delete_index_quietly(&name).await;
    let docs = answer["docs"].as_array().expect("docs");
    assert_eq!(docs.len(), 4, "{answer}");
    assert_eq!(
        docs[0],
        json!({
            "_index": name, "_id": "1", "_version": 1, "_seq_no": 0, "_primary_term": 1, "found": true,
            "_source": {"a": 1, "b": {"c": 2, "d": 3}},
        })
    );
    assert_eq!(
        docs[1],
        json!({"_index": name, "_id": "nope", "found": false})
    );
    assert_eq!(docs[2]["_index"], json!(missing_index), "{answer}");
    assert_eq!(docs[2]["_id"], "1", "{answer}");
    assert_eq!(
        docs[2]["error"]["type"], "index_not_found_exception",
        "{answer}"
    );
    assert_eq!(
        docs[2]["error"]["reason"],
        json!(format!("no such index [{missing_index}]")),
        "{answer}"
    );
    assert_eq!(
        docs[3],
        json!({"_index": name, "_id": "2", "_version": 1, "_seq_no": 1, "_primary_term": 1, "found": true})
    );
}

#[tokio::test]
async fn mget_on_an_index_takes_ids_and_filters_sources() {
    let name = index_with_two_documents("mget-ids").await;

    let included = ok(
        "GET",
        &format!("/{name}/_mget?_source_includes=b"),
        Some(r#"{"ids":["1","2"]}"#),
    )
    .await;
    let excluded = ok(
        "POST",
        &format!("/{name}/_mget?_source_excludes=b.c"),
        Some(r#"{"docs":[{"_id":"1"}]}"#),
    )
    .await;
    let per_doc = ok(
        "POST",
        &format!("/{name}/_mget?_source=false"),
        Some(r#"{"docs":[{"_id":"1","_source":["a"]},{"_id":"2"}]}"#),
    )
    .await;

    delete_index_quietly(&name).await;
    let sources = |answer: &Value| -> Vec<Value> {
        answer["docs"]
            .as_array()
            .expect("docs")
            .iter()
            .map(|doc| doc.get("_source").cloned().unwrap_or(Value::Null))
            .collect()
    };
    assert_eq!(
        sources(&included),
        [json!({"b": {"c": 2, "d": 3}}), json!({})]
    );
    assert_eq!(sources(&excluded), [json!({"a": 1, "b": {"d": 3}})]);
    assert_eq!(sources(&per_doc), [json!({"a": 1}), Value::Null]);
}

#[tokio::test]
async fn mget_refuses_a_request_with_nothing_to_get_or_no_index() {
    let empty = refused("POST", "/_mget", Some(r#"{"docs":[]}"#)).await;
    let no_index = refused("POST", "/_mget", Some(r#"{"ids":["1"]}"#)).await;
    let unknown = refused(
        "POST",
        "/_mget",
        Some(r#"{"docs":[{"_index":"a","_id":"1","foo":1}]}"#),
    )
    .await;

    assert_eq!(
        empty,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: no documents to get;".to_owned()
        )
    );
    assert_eq!(
        no_index,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: index is missing for doc 0;".to_owned()
        )
    );
    assert_eq!(
        unknown,
        (
            400,
            "parse_exception".to_owned(),
            "failed to parse multi get request. unknown field [foo]".to_owned()
        )
    );
}

/// Names are read as texts, also from numbers, flags and lists; `null` is none.
#[rstest]
#[case::numbers(json!({"_index": 1, "_id": 1}), "1", "no such index [1]")]
#[case::no_names(json!({"_index": "", "_id": "1"}), "", "no such index []")]
#[case::list(json!({"_index": ["<index>"], "_id": ["2", 1], "routing": null}), "<index>", "")]
#[case::flag(json!({"_index": "<index>", "_id": true}), "<index>", "")]
#[case::nothing(json!({"_index": "<index>", "_id": ""}), "<index>", "Ids can't be empty")]
#[case::path(json!({"_index": null, "_id": "1"}), "<index>", "")]
#[tokio::test]
async fn names_are_texts(#[case] doc: Value, #[case] index: &str, #[case] reason: &str) {
    let name = index_with_two_documents("mget-names").await;
    let body = json!({"docs": [doc]}).to_string().replace("<index>", &name);
    let answer = ok("POST", &format!("/{name}/_mget"), Some(&body)).await;
    delete_index_quietly(&name).await;
    let item = &answer["docs"][0];
    assert_eq!(item["_index"], index.replace("<index>", &name));
    assert_eq!(item["error"]["reason"].as_str().unwrap_or_default(), reason);
    let is_there = doc["_id"] != true && reason.is_empty();
    assert_eq!(item["found"] == true, is_there, "{answer}");
}

#[rstest]
#[case::both(json!({"docs": [{}]}), "1: index is missing for doc 0;2: id is missing for doc 0;")]
#[case::null(json!({"docs": [{"_index": null, "_id": "1"}]}), "1: index is missing for doc 0;")]
#[case::each(
    json!({"docs": [{"_index": "a"}, {"_id": "1"}]}),
    "1: id is missing for doc 0;2: index is missing for doc 1;"
)]
#[tokio::test]
async fn every_name_that_is_missing_is_told(#[case] body: Value, #[case] missing: &str) {
    let (status, kind, reason) = refused("POST", "/_mget", Some(&body.to_string())).await;
    assert_eq!(
        (status, kind.as_str()),
        (400, "action_request_validation_exception")
    );
    assert_eq!(reason, format!("Validation Failed: {missing}"));
}
