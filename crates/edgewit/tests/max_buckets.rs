//! `search.max_buckets` set through `PUT /_cluster/settings` limits the empty buckets a histogram fills in. The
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
