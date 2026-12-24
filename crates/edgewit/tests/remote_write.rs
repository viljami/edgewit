//! Samples that a Prometheus sends to `/_prometheus/api/v1/write` (ADR 0190).

use std::sync::Arc;

use axum::http::StatusCode;
use axum_test::{TestResponse, TestServer};
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_metrics::wire::{push_bytes, push_double, push_integer};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A request of Prometheus 3.8.1.
const REQUEST: &[u8] = include_bytes!("../../edgewit-metrics/tests/remote_write/request.snappy");

const WRITE: &str = "/_prometheus/api/v1/write?refresh=true";

fn server() -> (TempDir, TestServer) {
    let data = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    (data, TestServer::new(edgewit::app(Arc::new(engine))))
}

async fn send(server: &TestServer, path: &str, body: &[u8]) -> TestResponse {
    let request = server.post(path).bytes(body.to_vec().into());
    request
        .content_type("application/x-protobuf")
        .add_header("content-encoding", "snappy")
        .await
}

async fn count(server: &TestServer, index: &str, query: Value) -> Value {
    let search = json!({ "query": query });
    let path = format!("/{index}/_count");
    let answer: Value = server.post(&path).json(&search).await.json();
    answer["count"].clone()
}

#[rstest]
#[case::by_itself(WRITE, "metrics-otel-v1")]
#[case::another_index("/site/_prometheus/api/v1/write?refresh=true", "site")]
#[tokio::test]
async fn a_prometheus_writes_to_a_data_stream(#[case] path: &str, #[case] stream: &str) {
    let (_data, server) = server();
    // The second time stores nothing twice.
    for _ in 0..2 {
        let answer = send(&server, path, REQUEST).await;
        answer.assert_status(StatusCode::NO_CONTENT);
        assert!(answer.as_bytes().is_empty());
    }
    let streams: Value = server.get("/_data_stream").await.json();
    assert_eq!(streams["data_streams"][0]["name"], stream);
    let rooms = json!({"bool": {"filter": [
        {"term": {"name": "temperature_celsius"}},
        {"term": {"attributes.room": "north"}},
        {"range": {"value": {"gt": 21, "lt": 22}}},
    ]}});
    let all = count(&server, stream, rooms.clone()).await;
    let times = json!({"size": 0, "query": rooms, "aggs": {"times": {"cardinality": {"field": "@timestamp"}}}});
    let found: Value = server
        .post(&format!("/{stream}/_search"))
        .json(&times)
        .await
        .json();
    assert!(all.as_u64() > Some(0), "{all}");
    assert_eq!(found["aggregations"]["times"]["value"], all);
}

/// Sending it again would not help, so the answer is a 400, after which a Prometheus goes on.
#[tokio::test]
async fn the_samples_that_can_be_stored_are() {
    let (_data, server) = server();
    let mut request = Vec::new();
    for label in ["__name__", "room"] {
        let mut name = Vec::new();
        push_bytes(&mut name, 1, label.as_bytes());
        push_bytes(&mut name, 2, b"load");
        let mut sample = Vec::new();
        push_double(&mut sample, 1, 1.5);
        push_integer(&mut sample, 2, 1_766_500_000_000);
        let mut series = Vec::new();
        push_bytes(&mut series, 1, &name);
        push_bytes(&mut series, 2, &sample);
        push_bytes(&mut request, 1, &series);
    }
    let body = snap::raw::Encoder::new().compress_vec(&request).unwrap();
    let answer = send(&server, WRITE, &body).await;
    answer.assert_status(StatusCode::BAD_REQUEST);
    answer.assert_text("samples not stored: 1; a series has no name");
    assert_eq!(
        count(&server, "metrics-otel-v1", json!({"match_all": {}})).await,
        1
    );
}

#[tokio::test]
async fn remote_write_2_is_refused() {
    let (_data, server) = server();
    let answer = server
        .post(WRITE)
        .bytes(REQUEST.into())
        .content_type("application/x-protobuf;proto=io.prometheus.write.v2.Request")
        .await;
    answer.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(answer.text().contains("remote write 1.0"));
}
