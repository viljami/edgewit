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

    // How many objects each document has is kept once a search asked (ADR 0277).
    let inside = json!({"k": {"terms": {"field": "items.k", "size": 1000}}});
    let of_items = |inside: &Value| {
        let aggs = json!({"in": {"nested": {"path": "items"}, "aggs": inside}});
        let body = json!({"size": 0, "aggs": aggs});
        server.post("/orders/_search").json(&body)
    };
    let answer = of_items(&inside).await;
    answer.assert_status_ok();
    let answer = answer.json::<Value>();
    assert_eq!(answer["aggregations"]["in"]["doc_count"], 5000, "{answer}");
    let node_stats = &server;
    let used = |breaker: &'static str| async move {
        let stats = node_stats
            .get("/_nodes/stats/breaker")
            .await
            .json::<Value>();
        let mut nodes = stats["nodes"].as_object().expect("nodes").values();
        let node = nodes.next().expect("this node");
        let used = &node["breakers"][breaker]["estimated_size_in_bytes"];
        used.as_u64().expect("bytes")
    };
    let kept = used("fielddata").await;
    assert!((500 * 4..10_000).contains(&kept), "{kept}");

    // Which objects have a score is told by the objects themselves.
    let weighted =
        json!({"function_score": {"query": {"match_all": {}}, "weight": 2, "min_score": 1}});
    let refused = search(weighted).await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let error = refused.json::<Value>();
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "circuit_breaking_exception", "{error}");
    let reason = cause["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("[request] Data too large, data for [nested] would be ["),
        "{error}"
    );

    // Whose `_id` an object has is told by the objects themselves.
    let mut inside = inside;
    inside["n"] = json!({"value_count": {"field": "_id"}});
    let refused = of_items(&inside).await;
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let error = refused.json::<Value>();
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "circuit_breaking_exception", "{error}");

    // What the columns tell needs no objects (ADR 0219).
    let of_one = json!({"term": {"items.k": "k1"}});
    let others = json!({"bool": {"must_not": [of_one]}});
    for (query, total) in [(json!({"match_all": {}}), 500), (others, 499), (of_one, 1)] {
        let answer = search(query).await;
        answer.assert_status_ok();
        assert_eq!(answer.json::<Value>()["hits"]["total"]["value"], total);
    }
    assert_eq!(used("fielddata").await, kept);
    assert_eq!(used("request").await, 0, "the memory is given back");
}
