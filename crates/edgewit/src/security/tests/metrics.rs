//! Metrics that devices send (ADR 0175), which a user may write where the same user may write documents.

use axum::http::StatusCode;
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};

use super::{as_user, fixture, fixture::Fixture, indices};

async fn send(fixture: &Fixture, user: &str, path: &str) -> TestResponse {
    let points = json!([{"asDouble": 1.5, "timeUnixNano": "1766500000000000000"}]);
    let metrics = json!([{"name": "load", "gauge": {"dataPoints": points}}]);
    let (name, value) = as_user(user);
    fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&json!({"resourceMetrics": [{"scopeMetrics": [{"metrics": metrics}]}]}))
        .await
}

#[rstest]
#[case::anywhere("admin", "/_otlp/v1/metrics", StatusCode::OK)]
#[case::where_it_may("writer", "/logs-b/_otlp/v1/metrics", StatusCode::OK)]
#[case::elsewhere("writer", "/_otlp/v1/metrics", StatusCode::FORBIDDEN)]
#[case::a_reader("reader", "/logs-a/_otlp/v1/metrics", StatusCode::FORBIDDEN)]
#[tokio::test]
async fn metrics_go_where_their_user_may_write(
    #[case] user: &str,
    #[case] path: &str,
    #[case] status: StatusCode,
) {
    let fixture = fixture();
    indices(&fixture.server).await;
    let answer = send(&fixture, user, path).await;
    answer.assert_status(status);
    if status == StatusCode::OK {
        assert_eq!(answer.json::<Value>(), json!({}));
    }
}

/// The user of the request is the one who writes, also after a pipeline.
#[tokio::test]
async fn a_pipeline_moves_metrics_only_where_their_user_may_write() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("admin");
    fixture
        .server
        .put("/_ingest/pipeline/move")
        .add_header(name, value)
        .json(&json!({"processors": [{"set": {"field": "_index", "value": "secret"}}]}))
        .await
        .assert_status_ok();

    let answer = send(&fixture, "writer", "/logs-a/_otlp/v1/metrics?pipeline=move").await;

    answer.assert_status_ok();
    let answer: Value = answer.json();
    assert_eq!(answer["partialSuccess"]["rejectedDataPoints"], "1");
    let why = answer["partialSuccess"]["errorMessage"].as_str().unwrap();
    assert!(
        why.contains("no permissions for [indices:data/write/bulk[s]]"),
        "{why}"
    );
}
