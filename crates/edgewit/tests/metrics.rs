//! Metrics that OpenTelemetry clients send to `/_otlp/v1/metrics` (ADR 0175).

use std::{io::Write, sync::Arc};

use axum::http::StatusCode;
use axum_test::{TestResponse, TestServer};
use edgewit::{
    node::Node,
    pressure::{self, Pressure},
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use flate2::{Compression, write::GzEncoder};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// One request in both formats, written by OpenTelemetry's own Python library (opentelemetry-proto 1.46.2).
const PROTOBUF: &[u8] = include_bytes!("../../edgewit-metrics/tests/otlp/request.pb");
const JSON: &[u8] = include_bytes!("../../edgewit-metrics/tests/otlp/request.json");

const OTLP: &str = "/_otlp/v1/metrics?refresh=true";
const AS_PROTOBUF: &str = "application/x-protobuf";
const AS_JSON: &str = "application/json";

fn server() -> (TempDir, TestServer) {
    let data = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    (data, TestServer::new(edgewit::app(Arc::new(engine))))
}

/// A server whose writes may take `limit` of memory at once.
fn server_with_room(limit: &str) -> (TempDir, TestServer) {
    let data = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    let limited = Arc::new(Pressure::new(limit));
    let node = Node {
        pressure: Arc::clone(&limited),
        ..Node::default()
    };
    let app = edgewit::app_with(Arc::new(engine), Arc::new(node));
    (data, TestServer::new(pressure::layer(app, limited)))
}

async fn send(server: &TestServer, path: &str, content_type: &str, body: &[u8]) -> TestResponse {
    let request = server.post(path).bytes(body.to_vec().into());
    request.content_type(content_type).await
}

/// Sends `points` of the gauge `load`, and returns the answer.
async fn gauge(server: &TestServer, path: &str, points: Value) -> TestResponse {
    let metric = json!({"name": "load", "gauge": {"dataPoints": points}});
    let body = json!({"resourceMetrics": [{"scopeMetrics": [{"metrics": [metric]}]}]});
    send(server, path, AS_JSON, body.to_string().as_bytes()).await
}

/// The stored documents of `index`, by the name of the metric and then its value.
async fn stored(server: &TestServer, index: &str) -> Vec<Value> {
    let search = json!({"size": 100, "sort": ["name", {"value": "asc"}]});
    let path = format!("/{index}/_search");
    let answer: Value = server.post(&path).json(&search).await.json();
    let hits = answer["hits"]["hits"].as_array().expect("hits").iter();
    hits.map(|hit| hit["_source"].clone()).collect()
}

#[rstest]
#[case::protobuf(AS_PROTOBUF, PROTOBUF)]
#[case::json("application/json; charset=utf-8", JSON)]
#[tokio::test]
async fn each_data_point_is_a_document(#[case] content_type: &str, #[case] body: &[u8]) {
    let (_data, server) = server();

    let answer = send(&server, OTLP, content_type, body).await;

    answer.assert_status_ok();
    let documents = stored(&server, "metrics-otel-v1").await;
    let kinds: Vec<_> = documents
        .iter()
        .map(|document| (document["name"].as_str(), document["kind"].as_str()))
        .collect();
    let expected = [
        ("latency", "HISTOGRAM"),
        ("openings", "SUM"),
        ("pressure", "EXPONENTIAL_HISTOGRAM"),
        ("temperature", "GAUGE"),
        ("temperature", "GAUGE"),
        ("wait", "SUMMARY"),
    ];
    assert_eq!(kinds, expected.map(|(name, kind)| (Some(name), Some(kind))));
}

#[rstest]
#[case::protobuf(AS_PROTOBUF, PROTOBUF, b"")]
#[case::json(AS_JSON, JSON, b"{}")]
#[case::no_metrics(AS_JSON, b"{}", b"{}")]
#[tokio::test]
async fn success_is_answered_in_the_format_of_the_request(
    #[case] content_type: &str,
    #[case] body: &[u8],
    #[case] expected: &[u8],
) {
    let (_data, server) = server();
    let answer = send(&server, OTLP, content_type, body).await;
    answer.assert_status_ok();
    answer.assert_header("content-type", content_type);
    assert_eq!(answer.as_bytes(), expected);
}

#[tokio::test]
async fn a_compressed_request_is_read() {
    let (_data, server) = server();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(PROTOBUF).unwrap();

    let request = server.post(OTLP).bytes(gzip.finish().unwrap().into());
    let answer = request
        .content_type(AS_PROTOBUF)
        .add_header("content-encoding", "gzip")
        .await;

    answer.assert_status_ok();
    assert_eq!(stored(&server, "metrics-otel-v1").await.len(), 6);
}

#[tokio::test]
async fn a_request_sent_again_stores_nothing_twice() {
    let (_data, server) = server();
    for _ in 0..2 {
        let answer = send(&server, OTLP, AS_JSON, JSON).await;
        assert_eq!(answer.json::<Value>(), json!({}));
    }
    assert_eq!(stored(&server, "metrics-otel-v1").await.len(), 6);
}

#[tokio::test]
async fn the_metrics_are_a_data_stream_that_can_be_queried_as_metrics() {
    let (_data, server) = server();
    send(&server, OTLP, AS_PROTOBUF, PROTOBUF).await;

    let stream: Value = server.get("/_data_stream/metrics-otel-v1").await.json();
    let search = json!({
        "size": 0,
        "query": {"bool": {"filter": [
            {"term": {"resource.attributes.service.name": "greenhouse"}},
            {"range": {"@timestamp": {"gte": "2025-12-23T14:26:40.123456789Z", "lt": "2025-12-23T14:26:40.123456790Z"}}},
        ]}},
        "aggs": {
            "rooms": {"terms": {"field": "attributes.room"}, "aggs": {"mean": {"avg": {"field": "value"}}}},
            "slow": {"nested": {"path": "buckets"}, "aggs": {
                "above": {"filter": {"range": {"buckets.min": {"gte": 10}}},
                    "aggs": {"count": {"sum": {"field": "buckets.count"}}}},
            }},
        },
    });
    let found: Value = server
        .post("/metrics-otel-v1/_search")
        .json(&search)
        .await
        .json();

    assert_eq!(
        stream["data_streams"][0]["template"],
        "edgewit-metrics-metrics-otel-v1"
    );
    assert_eq!(found["hits"]["total"]["value"], 6, "{found}");
    let room = &found["aggregations"]["rooms"]["buckets"][0];
    assert_eq!(
        (&room["key"], &room["mean"]["value"]),
        (&json!("north"), &json!(21.5))
    );
    assert_eq!(
        found["aggregations"]["slow"]["above"]["count"]["value"],
        5.0
    );
}

#[tokio::test]
async fn the_path_can_name_another_index_with_a_template_of_its_own() {
    let (_data, server) = server();
    let template = json!({
        "index_patterns": ["site-*"],
        "template": {"mappings": {"properties": {"name": {"type": "text"}}}},
    });
    server
        .put("/_index_template/sites")
        .json(&template)
        .await
        .assert_status_ok();

    let points = json!([{"timeUnixNano": "1766500000000000000", "asDouble": 0.5}]);
    for index in ["site-a", "other"] {
        let path = format!("/{index}/_otlp/v1/metrics?refresh=true");
        gauge(&server, &path, points.clone())
            .await
            .assert_status_ok();
    }

    let mapping: Value = server.get("/site-a/_mapping").await.json();
    assert_eq!(
        mapping["site-a"]["mappings"]["properties"]["name"]["type"],
        "text"
    );
    let stream: Value = server.get("/_data_stream/other").await.json();
    assert_eq!(
        stream["data_streams"][0]["template"],
        "edgewit-metrics-other"
    );
    server
        .get("/_data_stream/metrics-otel-v1")
        .await
        .assert_status_not_found();
}

#[tokio::test]
async fn a_pipeline_runs_on_the_documents() {
    let (_data, server) = server();
    let pipeline = json!({"processors": [{"set": {"field": "site", "value": "barn"}}]});
    server
        .put("/_ingest/pipeline/site")
        .json(&pipeline)
        .await
        .assert_status_ok();

    let path = "/_otlp/v1/metrics?refresh=true&pipeline=site";
    gauge(&server, path, json!([{"timeUnixNano": 1, "asInt": "3"}]))
        .await
        .assert_status_ok();

    assert_eq!(stored(&server, "metrics-otel-v1").await[0]["site"], "barn");
}

#[tokio::test]
async fn attributes_that_disagree_do_not_refuse_a_point() {
    let (_data, server) = server();
    let point = |value: Value| json!({"asInt": 1, "attributes": [{"key": "disk", "value": value}]});
    let points = json!([
        point(json!({"intValue": 1})),
        point(json!({"stringValue": "sda"})),
        point(
            json!({"kvlistValue": {"values": [{"key": "name", "value": {"stringValue": "sda"}}]}})
        ),
    ]);
    let answer = gauge(&server, OTLP, points).await;
    assert_eq!(answer.json::<Value>(), json!({}));
    assert_eq!(stored(&server, "metrics-otel-v1").await.len(), 3);
}

/// Points that hold nothing are left out, and those that cannot be stored are counted; the rest is stored.
#[tokio::test]
async fn points_that_cannot_be_stored_are_counted() {
    let (_data, server) = server();
    let points = json!([
        {"asDouble": 1.0},
        {"asDouble": "NaN"},
        {},
        {"flags": 1},
        {"asInt": 1, "timeUnixNano": "18446744073709551615"},
    ]);
    let answer = gauge(&server, OTLP, points).await;

    answer.assert_status_ok();
    assert_eq!(
        answer.json::<Value>(),
        json!({"partialSuccess": {
            "rejectedDataPoints": "3", "errorMessage": "a data point has no finite value",
        }})
    );
    let documents = stored(&server, "metrics-otel-v1").await;
    assert_eq!(documents.len(), 1);
    let year = documents[0]["@timestamp"].as_str().unwrap()[..4]
        .parse::<u32>()
        .unwrap();
    assert!(year >= 2025, "a point without a time has the time it came");
}

#[tokio::test]
async fn what_the_index_refuses_is_counted_in_protobuf_too() {
    let (_data, server) = server();
    let strict = json!({"mappings": {"dynamic": "strict", "properties": {}}});
    server.put("/strict").json(&strict).await.assert_status_ok();
    let answer = send(&server, "/strict/_otlp/v1/metrics", AS_PROTOBUF, PROTOBUF).await;

    answer.assert_status_ok();
    let body = answer.as_bytes();
    // Field 1, a message: its field 1 is the count, its field 2 the reason.
    assert_eq!((body[0], &body[2..5]), (0x0a, &[0x08, 6, 0x12][..]));
    let reason = String::from_utf8_lossy(&body[6..]);
    assert!(reason.contains("strict"), "{reason}");
}

#[rstest]
#[case::format(
    "text/plain",
    b"{}",
    StatusCode::UNSUPPORTED_MEDIA_TYPE,
    "Content-Type must be"
)]
#[case::no_json(AS_JSON, b"load 1", StatusCode::BAD_REQUEST, "not JSON")]
#[case::other_json(
    AS_JSON,
    br#"{"resourceMetrics": 1}"#,
    StatusCode::BAD_REQUEST,
    "not OTLP"
)]
#[case::protobuf(AS_PROTOBUF, b"load 1", StatusCode::BAD_REQUEST, "not OTLP")]
#[tokio::test]
async fn a_request_that_cannot_be_read_says_why(
    #[case] content_type: &str,
    #[case] body: &[u8],
    #[case] status: StatusCode,
    #[case] why: &str,
) {
    let (_data, server) = server();
    let answer = send(&server, OTLP, content_type, body).await;
    answer.assert_status(status);
    let text = String::from_utf8_lossy(answer.as_bytes()).into_owned();
    assert!(text.contains(why), "{text}");
}

#[tokio::test]
async fn a_blocked_cluster_takes_no_metrics() {
    let (_data, server) = server();
    let block = json!({"persistent": {"cluster.blocks.read_only": true}});
    server
        .put("/_cluster/settings")
        .json(&block)
        .await
        .assert_status_ok();
    let answer = send(&server, OTLP, AS_JSON, JSON).await;
    answer.assert_status_forbidden();
}

#[tokio::test]
async fn no_index_is_created_against_the_settings() {
    let (_data, server) = server();
    let off = json!({"persistent": {"action.auto_create_index": "false"}});
    server
        .put("/_cluster/settings")
        .json(&off)
        .await
        .assert_status_ok();
    let answer: Value = send(&server, OTLP, AS_JSON, JSON).await.json();
    assert_eq!(answer["partialSuccess"]["rejectedDataPoints"], "6");
    let templates: Value = server.get("/_index_template").await.json();
    assert_eq!(templates["index_templates"], json!([]));
}

/// `indexing_pressure.memory.limit` counts the bytes a body is read into: once, whether they came compressed or not.
#[rstest]
#[case::compressed(true, 100_000, StatusCode::TOO_MANY_REQUESTS)]
#[case::compressed_but_small(true, 60_000, StatusCode::OK)]
#[case::plain(false, 60_000, StatusCode::OK)]
#[tokio::test]
async fn an_unpacked_body_counts_as_memory(
    #[case] compressed: bool,
    #[case] size: usize,
    #[case] status: StatusCode,
) {
    let (_data, server) = server_with_room("100000b");
    let mut body = b"{}".to_vec();
    body.resize(size, b' ');
    let mut request = server.post(OTLP).content_type(AS_JSON);
    if compressed {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(&body).unwrap();
        body = gzip.finish().unwrap();
        request = request.add_header("content-encoding", "gzip");
    }

    request.bytes(body.into()).await.assert_status(status);
}

/// A pipeline can make many documents of one data point, so a small request can take much memory.
#[rstest]
#[case::more_than_there_is(200, StatusCode::TOO_MANY_REQUESTS)]
#[case::less(20, StatusCode::OK)]
#[tokio::test]
async fn what_a_pipeline_splits_a_data_point_into_counts_as_memory(
    #[case] parts: usize,
    #[case] status: StatusCode,
) {
    let (_data, server) = server_with_room("100000b");
    let pipeline = json!({"processors": [
        {"set": {"field": "text", "value": "x".repeat(1000)}},
        {"set": {"field": "parts", "value": vec![1; parts]}},
        {"split_document": {"field": "parts"}},
    ]});
    let made = server.put("/_ingest/pipeline/split").json(&pipeline).await;
    made.assert_status_ok();

    let path = "/_otlp/v1/metrics?pipeline=split";
    let answer = gauge(
        &server,
        path,
        json!([{"asDouble": 1.0, "timeUnixNano": "1"}]),
    )
    .await;

    answer.assert_status(status);
}
