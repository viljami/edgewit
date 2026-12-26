//! `indices.breaker.request.limit` set through `PUT /_cluster/settings` limits the memory of the running searches. The
//! limit is the node's, so this file runs alone in its own process.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

#[tokio::test]
async fn a_search_that_would_keep_too_much_is_refused_and_the_node_goes_on() {
    let server = server();
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"a": {"type": "keyword"}, "b": {"type": "keyword"}}}}))
        .await
        .assert_status_ok();
    let mut lines = String::new();
    for n in 0..2000 {
        lines.push_str("{\"index\":{}}\n");
        lines.push_str(&json!({"a": format!("a{n}"), "b": format!("b{n}")}).to_string());
        lines.push('\n');
    }
    server
        .post("/logs/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(lines.into())
        .await
        .assert_status_ok();
    // All of them: of a few, only those would be kept.
    let pairs = json!({"size": 0, "aggs": {"a": {
        "terms": {"field": "a", "size": 2000},
        "aggs": {"b": {"terms": {"field": "b"}}}
    }}});

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.breaker.request.limit": "100kb"}}))
        .await
        .assert_status_ok();
    let refused = server.post("/logs/_search").json(&pairs).await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let error = refused.json::<Value>();
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "circuit_breaking_exception", "{error}");
    let reason = cause["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("[request] Data too large, data for [aggregations] would be [")
            && reason.ends_with("which is larger than the limit of [102400/100kb]"),
        "{error}"
    );
    assert_eq!(cause["bytes_limit"], 102_400, "{error}");
    assert_eq!(cause["durability"], "TRANSIENT", "{error}");

    // The error around it is OpenSearch's too.
    let failed = &error["error"];
    assert_eq!(failed["type"], "search_phase_execution_exception");
    assert_eq!(failed["reason"], "all shards failed");
    assert_eq!(failed["phase"], "query");
    assert_eq!(failed["failed_shards"][0]["index"], "logs");
    assert_eq!(&failed["failed_shards"][0]["reason"], cause);
    assert_eq!(&failed["caused_by"], cause);

    // A search that keeps little still runs, and the refused one gave its memory back.
    let small = json!({"size": 1, "aggs": {"n": {"value_count": {"field": "a"}}}});
    let answer = server.post("/logs/_search").json(&small).await;
    answer.assert_status_ok();
    let stats = server.get("/_nodes/stats/breaker").await.json::<Value>();
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next())
        .expect("this node");
    let request = &node["breakers"]["request"];
    assert_eq!(request["limit_size_in_bytes"], 102_400, "{stats}");
    assert_eq!(request["limit_size"], "100kb", "{stats}");
    assert_eq!(request["estimated_size_in_bytes"], 0, "{stats}");
    assert_eq!(request["tripped"], 1, "{stats}");

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.breaker.request.limit": null}}))
        .await
        .assert_status_ok();
    let answer = server.post("/logs/_search").json(&pairs).await;
    answer.assert_status_ok();
    let body = answer.json::<Value>();
    let buckets = body["aggregations"]["a"]["buckets"].as_array();
    assert_eq!(buckets.map(Vec::len), Some(2000), "{body}");
}

#[tokio::test]
async fn a_limit_that_is_no_size_is_refused() {
    let answer = server()
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.breaker.request.limit": "120%"}}))
        .await;
    answer.assert_status(StatusCode::BAD_REQUEST);
}
