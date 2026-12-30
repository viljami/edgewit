//! Painless scripts (ADR 0486) where OpenSearch's answers cannot be compared: what they do for updates at the same time,
//! where one is stopped, and how a `noop` is shown.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use futures_util::future::join_all;
use serde_json::{Value, json};

/// A node with the document `1` in `docs`.
async fn node() -> AppServer {
    let server = server();
    let written = server.put("/docs/_doc/1").json(&json!({"n": 0})).await;
    written.assert_status_success();
    server
}

async fn source(server: &AppServer) -> Value {
    server.get("/docs/_doc/1").await.json::<Value>()["_source"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_at_the_same_time_all_count() {
    let server = node().await;

    let update = |n: usize| {
        let script = format!("ctx._source.n++; ctx._source.last{} = ctx._source.n", n % 3);
        server
            .post("/docs/_update/1")
            .json(&json!({"script": script}))
            .into_future()
    };
    for answer in join_all((0..30).map(update)).await {
        answer.assert_status_ok();
    }

    let left = source(&server).await;
    assert_eq!(left["n"], 30, "{left}");
}

#[tokio::test]
async fn a_noop_shows_the_stored_document() {
    let server = node().await;
    let body = json!({"script": "ctx._source.n = 5; ctx.op = 'none'", "_source": ["n"]});

    let answer: Value = server.post("/docs/_update/1").json(&body).await.json();

    assert_eq!(answer["result"], "noop");
    assert_eq!(answer["get"]["_source"], json!({"n": 0}));
}

#[tokio::test]
async fn a_deletion_answers_what_it_did_with_a_filter_too() {
    let server = node().await;
    let body = json!({"script": "ctx.op = 'delete'", "_source": ["n"]});

    let answer = server.post("/docs/_update/1").json(&body).await;

    answer.assert_status_ok();
    assert_eq!(answer.json::<Value>()["result"], "deleted");
    let gone = server.get("/docs/_doc/1").await;
    gone.assert_status(StatusCode::NOT_FOUND);
}

/// The document to try a script on is in no index afterwards.
#[tokio::test]
async fn a_script_of_a_search_is_tried_on_a_document() {
    let server = server();
    let mapping = json!({"mappings": {"properties": {"n": {"type": "long"}}}});
    server.put("/docs").json(&mapping).await.assert_status_ok();
    let body = json!({"script": {"source": "doc['n'].value == 1"}, "context": "filter",
        "context_setup": {"index": "docs", "document": {"n": 1}}});

    let answer = server.post("/_scripts/painless/_execute").json(&body).await;

    answer.assert_json(&json!({"result": true}));
    let count: Value = server.get("/docs/_count").await.json();
    assert_eq!(count["count"], 0);
}

#[tokio::test]
async fn the_contexts_and_what_a_script_may_use_are_listed() {
    let server = server();

    let all: Value = server.get("/_scripts/painless/_context").await.json();
    let one = server
        .get("/_scripts/painless/_context?context=update")
        .await;

    let contexts = [
        "aggregation_selector",
        "aggs",
        "aggs_combine",
        "aggs_init",
        "aggs_map",
        "aggs_reduce",
        "analysis",
        "bucket_aggregation",
        "derived_field",
        "field",
        "filter",
        "ingest",
        "interval",
        "moving-function",
        "number_sort",
        "painless_test",
        "processor_conditional",
        "score",
        "script_heuristic",
        "search",
        "similarity",
        "similarity_weight",
        "string_sort",
        "terms_set",
        "trigger",
        "update",
    ];
    assert_eq!(all, json!({ "contexts": contexts }));
    let one: Value = one.json();
    let classes = one["classes"].as_array().unwrap();
    assert!(
        classes
            .iter()
            .any(|class| class["name"] == "java.lang.Math")
    );
}
