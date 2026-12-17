//! `POST /{index}/_update_by_query` without a script, as OpenSearch 3.10.1 answers it: every match is indexed again
//! with its current source.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    delete_by_query::{counters, index_with_documents},
    index::{delete_index_quietly, put_index, unique_name},
};

fn updated(total: u64) -> Value {
    json!({
        "timed_out": false, "total": total, "updated": total, "deleted": 0, "batches": u64::from(total > 0),
        "version_conflicts": 0, "noops": 0, "retries": {"bulk": 0, "search": 0}, "throttled_millis": 0,
        "requests_per_second": -1.0, "throttled_until_millis": 0, "failures": [],
    })
}

#[tokio::test]
async fn update_by_query_writes_every_match_again() {
    let index = index_with_documents("ubq").await;

    let by_term = ok(
        "POST",
        &format!("/{index}/_update_by_query?refresh=true"),
        Some(r#"{"query":{"term":{"s":"a"}}}"#),
    )
    .await;
    let everything = ok(
        "POST",
        &format!("/{index}/_update_by_query?refresh=true"),
        None,
    )
    .await;
    let first = ok("GET", &format!("/{index}/_doc/1"), None).await;
    let fifth = ok("GET", &format!("/{index}/_doc/5"), None).await;
    let count = ok("GET", &format!("/{index}/_count"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(counters(&by_term), updated(3));
    assert_eq!(counters(&everything), updated(5));
    assert_eq!(first["_version"], 3, "{first}");
    assert_eq!(first["_source"], json!({"x": 1, "s": "a"}));
    assert_eq!(fifth["_version"], 2, "{fifth}");
    assert_eq!(count["count"], 5, "{count}");
}

#[tokio::test]
async fn update_by_query_indexes_a_field_mapped_after_the_documents() {
    let name = unique_name("ubq-mapping");
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"dynamic": false, "properties": {"x": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = r#"{"index":{"_id":"1"}}
{"x":1,"tag":"red"}
{"index":{"_id":"2"}}
{"x":2,"tag":"blue"}
"#;
    let (status, answer) = call("POST", &format!("/{name}/_bulk?refresh=true"), Some(bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    ok(
        "PUT",
        &format!("/{name}/_mapping"),
        Some(r#"{"properties":{"tag":{"type":"keyword"}}}"#),
    )
    .await;
    let red = r#"{"query":{"term":{"tag":"red"}}}"#;

    let before = ok("POST", &format!("/{name}/_count"), Some(red)).await;
    let answer = ok(
        "POST",
        &format!("/{name}/_update_by_query?refresh=true&conflicts=proceed"),
        Some(r#"{"query":{"match_all":{}}}"#),
    )
    .await;
    let after = ok("POST", &format!("/{name}/_count"), Some(red)).await;

    delete_index_quietly(&name).await;
    assert_eq!(before["count"], 0, "{before}");
    assert_eq!(counters(&answer), updated(2));
    assert_eq!(after["count"], 1, "{after}");
}

#[tokio::test]
async fn update_by_query_refuses_what_opensearch_refuses() {
    let index = index_with_documents("ubq-refused").await;
    let path = format!("/{index}/_update_by_query");
    let missing = unique_name("ubq-missing");

    let cases = [
        (
            refused("POST", &path, Some(r#"{"query":{"nope":{}}}"#)).await,
            (400, "parsing_exception", "unknown query [nope]".to_owned()),
        ),
        (
            refused("POST", &format!("{path}?conflicts=x"), None).await,
            (
                400,
                "illegal_argument_exception",
                "conflicts may only be \"proceed\" or \"abort\" but was [x]".to_owned(),
            ),
        ),
        (
            refused("POST", &format!("/{missing}/_update_by_query"), None).await,
            (
                404,
                "index_not_found_exception",
                format!("no such index [{missing}]"),
            ),
        ),
    ];
    let count = ok("GET", &format!("/{index}/_count"), None).await;

    delete_index_quietly(&index).await;
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
    assert_eq!(count["count"], 5, "{count}");
}
