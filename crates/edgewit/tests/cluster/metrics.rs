//! Metrics that OpenTelemetry clients send to a cluster (ADR 0175): any node takes them, and every node finds them.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

fn request(value: usize) -> String {
    let points = json!([{"asInt": value.to_string(), "timeUnixNano": "1766500000000000000"}]);
    let metrics = json!([{"name": "load", "gauge": {"dataPoints": points}}]);
    json!({"resourceMetrics": [{"scopeMetrics": [{"metrics": metrics}]}]}).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn any_node_takes_metrics() {
    let cluster = Cluster::start().await;
    let path = "/_otlp/v1/metrics?refresh=true";
    // The first ones arrive before the data stream exists, at once.
    let (zero, one) = (request(0), request(1));
    let first = tokio::join!(
        cluster.call(0, Method::POST, path, Some(&zero)),
        cluster.call(1, Method::POST, path, Some(&one)),
    );
    let two = cluster.call(2, Method::POST, path, Some(&request(2))).await;
    // One that a client sends again, to another node.
    let again = cluster.call(2, Method::POST, path, Some(&zero)).await;
    for answer in [first.0, first.1, two, again] {
        assert_eq!(answer, (StatusCode::OK, json!({})));
    }

    for at in 0..cluster.nodes.len() {
        let found = cluster.get(at, "/metrics-otel-v1/_search?sort=value").await;
        let hits = found["hits"]["hits"].as_array().expect("hits").iter();
        let values: Vec<&Value> = hits.map(|hit| &hit["_source"]["value"]).collect();
        assert_eq!(values, [0.0, 1.0, 2.0], "node {at}");
        let streams = cluster.get(at, "/_data_stream").await;
        assert_eq!(streams["data_streams"][0]["name"], "metrics-otel-v1");
        assert_eq!(
            streams["data_streams"][0]["template"],
            "edgewit-metrics-metrics-otel-v1"
        );
    }
}
