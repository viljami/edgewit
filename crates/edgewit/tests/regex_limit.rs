//! The limit on regular expressions (ADR 0106) where OpenSearch has nothing to compare: how soon a refusal comes.

mod common;

use std::time::Instant;

use axum::http::StatusCode;
use common::server;
use serde_json::json;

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
    assert!(
        !refused.status_code().is_success(),
        "{:?}",
        refused.status_code()
    );
    assert!(
        refused
            .text()
            .contains("too_complex_to_determinize_exception"),
        "{}",
        refused.text()
    );
    assert!(took.as_millis() < 100, "{took:?}");
}
