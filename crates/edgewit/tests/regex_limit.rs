//! The limit on regular expressions (ADR 0106) where OpenSearch has nothing to compare: how soon a refusal comes.

mod common;

use std::time::Instant;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

#[tokio::test]
async fn a_long_regular_expression_is_refused_at_once() {
    let server = server();
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"k": {"type": "keyword"}}}}))
        .await;
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"k": "a".repeat(5000)}))
        .await;

    let started = Instant::now();
    let refused = server
        .post("/logs/_search")
        .json(&json!({"query": {"regexp": {"k": "(a|b)*".repeat(834)}}}))
        .await;

    let took = started.elapsed();
    refused.assert_status(StatusCode::BAD_REQUEST);
    assert!(took.as_millis() < 100, "{took:?}");
}

#[tokio::test]
async fn a_regular_expression_too_large_to_determinize_is_refused_at_once() {
    let server = server();
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"k": {"type": "keyword"}}}}))
        .await;
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"k": "a".repeat(5000)}))
        .await;

    // A short pattern (well under index.max_regex_length) whose bounded repetition would need a huge automaton.
    let started = Instant::now();
    let refused = server
        .post("/logs/_search")
        .json(&json!({"query": {"regexp": {"k": "a{2000000}"}}}))
        .await;

    let took = started.elapsed();
    refused.assert_status(StatusCode::BAD_REQUEST);
    let answer = refused.json::<Value>();
    let failure = &answer["error"]["failed_shards"][0]["reason"];
    let why = "Determinizing automaton would require more than 10000 states.";
    assert_eq!(failure["type"], "query_shard_exception", "{answer}");
    assert_eq!(failure["reason"], format!("failed to create query: {why}"));
    let cause = json!({"type": "too_complex_to_determinize_exception", "reason": why});
    assert_eq!(failure["caused_by"], cause);
    assert!(took.as_millis() < 100, "{took:?}");
}

/// Each repetition is tried only as far as the text goes, so a large one that a query allows costs little.
#[tokio::test]
async fn a_larger_regular_expression_runs_when_the_query_allows_it() {
    let server = server();
    let mapping = json!({"mappings": {"properties": {"k": {"type": "keyword"}}}});
    server.put("/logs").json(&mapping).await;
    let document = json!({"k": "a".repeat(500)});
    let path = "/logs/_doc/1?refresh=true";
    server.put(path).json(&document).await;
    let search = |states: u32| {
        let query = json!({"k": {"value": "(a?){400000}", "max_determinized_states": states}});
        let body = json!({"query": {"regexp": query}});
        server.post("/logs/_search").json(&body)
    };

    // `(a?){n}` implies `2n + 1` states.
    search(800_000).await.assert_status(StatusCode::BAD_REQUEST);
    let found = search(1_000_000).await.json::<Value>();
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}
