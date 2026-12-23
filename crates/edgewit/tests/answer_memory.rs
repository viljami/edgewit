//! `indices.breaker.request.limit` also limits what `_msearch` and `_mget` keep until they answer. The limit is the
//! node's, so this file runs alone in its own process.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

/// The answers of a request with many searches, or of many documents, are kept until the last one is there.
#[tokio::test]
async fn a_small_request_with_a_large_answer_is_refused_in_part() {
    let server = server();
    let text = "x".repeat(100_000);
    let write = server.put("/logs/_doc/1?refresh=true");
    let write = write.json(&json!({ "text": text })).await;
    write.assert_status(StatusCode::CREATED);
    let set = async |limit: Value| {
        let body = json!({"transient": {"indices.breaker.request.limit": limit}});
        let answer = server.put("/_cluster/settings").json(&body).await;
        answer.assert_status_ok();
    };

    // One answer takes about 300 KB.
    set(json!("1mb")).await;
    let searches = "{}\n{}\n".repeat(10);
    let search = async || {
        let request = server.post("/logs/_msearch").bytes(searches.clone().into());
        let answer = request.content_type("application/x-ndjson").await;
        answer.assert_status_ok();
        let body: Value = answer.json();
        body["responses"].as_array().expect("answers").clone()
    };
    // A search that finds no memory is refused as one, before its answer is.
    let refused = |answer: &&Value| {
        let error = answer["error"].to_string();
        error.contains("circuit_breaking_exception")
    };
    let answers = search().await;
    assert_eq!(answers.len(), 10);
    let count = answers.iter().filter(refused).count();
    assert!((6..=8).contains(&count), "{count} refused");
    assert_eq!(answers[0]["hits"]["hits"][0]["_id"], "1");
    assert_eq!(answers[9]["status"], 429);

    let get = async || {
        let request = server.post("/logs/_mget");
        let answer = request.json(&json!({"ids": vec!["1"; 10]})).await;
        answer.assert_status_ok();
        let body: Value = answer.json();
        body["docs"].as_array().expect("documents").clone()
    };
    let docs = get().await;
    assert_eq!(docs.len(), 10);
    assert_eq!(docs.iter().filter(refused).count(), 7);
    assert_eq!(docs[0]["_source"]["text"], text.as_str());

    // Nothing stays counted.
    set(json!("10mb")).await;
    assert_eq!(search().await.iter().filter(refused).count(), 0);
    assert_eq!(get().await.iter().filter(refused).count(), 0);
}
