//! The objects a `nested` query or aggregation reads count towards `indices.breaker.request.limit`. The limit is the node's, so this
//! file runs alone in its own process.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

#[tokio::test]
async fn nested_searches_that_read_too_much_are_refused_and_the_node_goes_on() {
    let server = server();
    server
        .put("/orders")
        .json(
            &json!({"mappings": {"properties": {"items": {"type": "nested", "properties": {
                "k": {"type": "keyword"}, "p": {"type": "long"},
            }}}}}),
        )
        .await
        .assert_status_ok();
    let mut lines = String::new();
    for n in 0..500 {
        let items: Vec<Value> = (0..10)
            .map(|p| json!({"k": format!("k{n}"), "p": p}))
            .collect();
        lines.push_str("{\"index\":{}}\n");
        lines.push_str(&json!({ "items": items }).to_string());
        lines.push('\n');
    }
    server
        .post("/orders/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(lines.into())
        .await
        .assert_status_ok();
    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.breaker.request.limit": "1mb"}}))
        .await
        .assert_status_ok();
    let search = |query: Value| {
        let body = json!({"query": {"nested": {"path": "items", "query": query}}});
        server.post("/orders/_search").json(&body)
    };

    let refused = search(json!({"match_all": {}})).await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let error = refused.json::<Value>();
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "circuit_breaking_exception", "{error}");
    let reason = cause["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("[request] Data too large, data for [nested] would be ["),
        "{error}"
    );

    let aggs = json!({"in": {"nested": {"path": "items"}, "aggs": {"k": {"terms": {"field": "items.k"}}}}});
    let refused = server
        .post("/orders/_search")
        .json(&json!({"size": 0, "aggs": aggs}))
        .await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let error = refused.json::<Value>();
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "circuit_breaking_exception", "{error}");

    // What the columns tell needs no objects (ADR 0219).
    let of_one = json!({"term": {"items.k": "k1"}});
    for (query, total) in [(json!({"bool": {"must_not": [of_one]}}), 499), (of_one, 1)] {
        let answer = search(query).await;
        answer.assert_status_ok();
        assert_eq!(answer.json::<Value>()["hits"]["total"]["value"], total);
    }
    let stats = server.get("/_nodes/stats/breaker").await.json::<Value>();
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next())
        .expect("this node");
    assert_eq!(
        node["breakers"]["request"]["estimated_size_in_bytes"], 0,
        "the memory is given back: {stats}"
    );
}
