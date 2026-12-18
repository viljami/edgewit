use rstest::rstest;
use serde_json::{Value, json};

use super::apply;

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
