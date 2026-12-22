//! `indices.query.bool.max_clause_count` set through `PUT /_cluster/settings` limits the clauses of one `bool`. The
//! limit is the node's, so this file runs alone in its own process.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

#[tokio::test]
async fn the_cluster_setting_limits_the_clauses_of_a_bool() {
    let server = server();
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"t": {"type": "text"}}}}))
        .await
        .assert_status_ok();
    let three_words = json!({"query": {"match": {"t": "one two three"}}});

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.query.bool.max_clause_count": 2}}))
        .await
        .assert_status_ok();
    let refused = server.post("/logs/_search").json(&three_words).await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let error = refused.json::<Value>();
    assert_eq!(
        error["error"]["root_cause"][0]["reason"],
        "failed to create query: maxClauseCount is set to 2",
        "{error}"
    );

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.query.bool.max_clause_count": null}}))
        .await
        .assert_status_ok();
    server
        .post("/logs/_search")
        .json(&three_words)
        .await
        .assert_status_ok();
}
