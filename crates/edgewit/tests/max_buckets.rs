//! `search.max_buckets` set through `PUT /_cluster/settings` limits the buckets of a response. The
//! limit is the node's, so this file runs alone in its own process.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

/// A histogram over `v` from 0 to 100 with every empty bucket: 101 buckets for the one document.
fn wide_histogram() -> Value {
    json!({"size": 0, "aggs": {"h": {"histogram": {
        "field": "v", "interval": 1, "min_doc_count": 0, "extended_bounds": {"min": 0, "max": 100}
    }}}})
}

#[tokio::test]
async fn the_cluster_setting_limits_the_buckets_a_histogram_fills_in() {
    let server = server();
    server
        .put("/metrics")
        .json(&json!({"mappings": {"properties": {"v": {"type": "long"}}}}))
        .await
        .assert_status_ok();
    server
        .put("/metrics/_doc/1?refresh=true")
        .json(&json!({"v": 5}))
        .await
        .assert_status(StatusCode::CREATED);

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"search.max_buckets": 10}}))
        .await
        .assert_status_ok();
    let refused = server
        .post("/metrics/_search")
        .json(&wide_histogram())
        .await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let error = refused.json::<Value>();
    assert_eq!(
        error["error"]["type"], "too_many_buckets_exception",
        "{error}"
    );
    assert_eq!(
        error["error"]["reason"],
        "Trying to create too many buckets. Must be less than or equal to: [10] but was [11]. This limit can be set \
         by changing the [search.max_buckets] cluster level setting.",
        "{error}"
    );

    for number in 0..11 {
        server
            .put(&format!("/metrics/_doc/{number}?refresh=true"))
            .json(&json!({"v": number}))
            .await;
    }
    let terms = json!({"size": 0, "aggs": {"t": {"terms": {"field": "v", "size": 11}}}});
    let refused = server.post("/metrics/_search").json(&terms).await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let ten = json!({"size": 0, "aggs": {"t": {"terms": {"field": "v", "size": 10}}}});
    let shown = server.post("/metrics/_search").json(&ten).await;
    shown.assert_status_ok();
    let composite = |size: u32| {
        json!({"size": 0, "aggs": {"c": {"composite": {
            "size": size, "sources": [{"v": {"terms": {"field": "v"}}}]
        }}}})
    };
    // A composite counts the buckets of its page, not the ones it chose them from.
    let page = server.post("/metrics/_search").json(&composite(10)).await;
    page.assert_status_ok();
    let refused = server.post("/metrics/_search").json(&composite(11)).await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);

    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"search.max_buckets": null}}))
        .await
        .assert_status_ok();
    let filled = server
        .post("/metrics/_search")
        .json(&wide_histogram())
        .await;
    filled.assert_status_ok();
    let body = filled.json::<Value>();
    assert_eq!(
        body["aggregations"]["h"]["buckets"]
            .as_array()
            .map(Vec::len),
        Some(101),
        "{body}"
    );
}
