//! `GET /_prometheus/metrics`: the exporter plugin's gauges, read by Prometheus' own parser's rules (ADR 0081).

mod common;

use axum::http::{StatusCode, header::CONTENT_TYPE};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::json;

/// The value of the sample `name{labels}` whose labels include every one of `labels`.
fn sample(text: &str, name: &str, labels: &[&str]) -> Option<f64> {
    text.lines()
        .filter(|line| line.starts_with(&format!("{name}{{")))
        .find(|line| labels.iter().all(|label| line.contains(label)))
        .and_then(|line| line.rsplit(' ').next()?.parse().ok())
}

#[rstest]
#[tokio::test]
async fn metrics_count_the_cluster_the_node_and_each_index(server: AppServer) {
    server
        .put("/logs")
        .json(&json!({"settings": {"number_of_replicas": 1}}))
        .await
        .assert_status_ok();
    for id in 1..=3 {
        server
            .put(&format!("/logs/_doc/{id}?refresh=true"))
            .json(&json!({"n": id}))
            .await
            .assert_status(StatusCode::CREATED);
    }

    let response = server.get("/_prometheus/metrics").await;

    response.assert_status_ok();
    assert_eq!(response.header(CONTENT_TYPE), "text/plain; charset=UTF-8");
    let text = response.text();
    assert_eq!(sample(&text, "opensearch_cluster_status", &[]), Some(1.0));
    assert_eq!(
        sample(
            &text,
            "opensearch_cluster_shards_number",
            &[r#"type="unassigned""#]
        ),
        Some(1.0)
    );
    assert_eq!(
        sample(&text, "opensearch_indices_doc_number", &[r#"node=""#]),
        Some(3.0)
    );
    assert_eq!(
        sample(
            &text,
            "opensearch_indices_indexing_index_count",
            &[r#"nodeid=""#]
        ),
        Some(3.0)
    );
    assert_eq!(
        sample(&text, "opensearch_node_role_bool", &[r#"role="data""#]),
        Some(1.0)
    );
    assert_eq!(
        sample(&text, "opensearch_index_status", &[r#"index="logs""#]),
        Some(1.0)
    );
    assert_eq!(
        sample(
            &text,
            "opensearch_index_replicas_number",
            &[r#"index="logs""#]
        ),
        Some(1.0)
    );
    assert_eq!(
        sample(
            &text,
            "opensearch_index_doc_number",
            &[r#"index="logs""#, r#"context="primaries""#]
        ),
        Some(3.0)
    );
    assert_eq!(
        sample(&text, "opensearch_version_info", &[r#"version="3.10.1""#]),
        Some(1.0)
    );
    for line in text.lines().filter(|line| line.starts_with('#')) {
        assert!(
            line.starts_with("# HELP opensearch_") || line.starts_with("# TYPE opensearch_"),
            "{line}"
        );
    }
}

#[rstest]
#[tokio::test]
async fn metrics_refuse_an_unknown_parameter(server: AppServer) {
    let response = server
        .get("/_prometheus/metrics?bogus=1")
        .expect_failure()
        .await;

    response.assert_status_bad_request();
    assert_eq!(
        response.json::<serde_json::Value>()["error"]["reason"],
        "request [/_prometheus/metrics] contains unrecognized parameter: [bogus]"
    );
}
