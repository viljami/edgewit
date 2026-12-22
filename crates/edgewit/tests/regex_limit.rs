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
