use rstest::rstest;
use serde_json::{Value, json};

use axum::{body::to_bytes, http::StatusCode, response::IntoResponse as _};

use super::{apply, filtered};

fn nodes() -> Value {
    json!({
        "_nodes": {"total": 1},
        "cluster_name": "edgewit",
        "nodes": {
            "abc": {"version": "3.10.1", "ip": "127.0.0.1", "http": {"publish_address": "127.0.0.1:9200", "max": 1}},
        },
    })
}

#[rstest]
#[case::exact("cluster_name", json!({"cluster_name": "edgewit"}))]
#[case::wildcard_level(
    "nodes.*.version,nodes.*.http.publish_address",
    json!({"nodes": {"abc": {"version": "3.10.1", "http": {"publish_address": "127.0.0.1:9200"}}}})
)]
#[case::any_depth("**.publish_address", json!({"nodes": {"abc": {"http": {"publish_address": "127.0.0.1:9200"}}}}))]
#[case::partial_name("*node*", json!({"_nodes": {"total": 1}, "nodes": nodes()["nodes"]}))]
#[case::nothing_matches("missing", json!({}))]
#[case::exclusion("-nodes,-_nodes", json!({"cluster_name": "edgewit"}))]
#[case::include_then_exclude("nodes.*.http,-nodes.*.http.max", json!({"nodes": {"abc": {"http": {"publish_address": "127.0.0.1:9200"}}}}))]
fn filters_as_opensearch_does(#[case] paths: &str, #[case] expected: Value) {
    assert_eq!(apply(&nodes(), paths), expected);
}

#[test]
fn arrays_are_filtered_element_by_element() {
    let hits = json!({"hits": {"total": 2, "hits": [
        {"_id": "1", "_source": {"a": 1}},
        {"_id": "2", "_source": {"a": 2}},
    ]}});
    assert_eq!(
        apply(&hits, "hits.hits._id"),
        json!({"hits": {"hits": [{"_id": "1"}, {"_id": "2"}]}})
    );
}

/// An error stays whole, and one that succeeded in part does not.
#[rstest]
#[case::refused(StatusCode::BAD_REQUEST, json!({"error": {"reason": "no"}, "status": 400}), false)]
#[case::refused_with_more(StatusCode::BAD_REQUEST, json!({"error": "no", "took": 1}), true)]
#[case::fine(StatusCode::OK, json!({"error": "no", "status": 400}), true)]
#[tokio::test]
async fn an_error_is_not_filtered(
    #[case] status: StatusCode,
    #[case] body: Value,
    #[case] is_filtered: bool,
) {
    let response = (status, axum::Json(body.clone())).into_response();
    let answer = filtered(response, "missing", false).await;
    let answer = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    let expected = if is_filtered { json!({}) } else { body };
    assert_eq!(answer, expected);
}
