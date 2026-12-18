//! Log lines for the end-to-end tests of dashboards (Grafana, OpenSearch Dashboards): an index in Edgewit holding
//! six lines of the last half hour.

use std::{
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

use edgewit_e2e::base_url;
use reqwest::{Client, StatusCode};
use serde_json::json;

const MINUTE: i64 = 60_000;

/// Six log lines five minutes apart, the last five minutes ago: (minutes ago, level, service, latency, message).
const LINES: [(i64, &str, &str, i64, &str); 6] = [
    (30, "info", "a", 10, "started"),
    (25, "error", "a", 30, "disk full"),
    (20, "info", "b", 20, "request served"),
    (15, "error", "b", 40, "timeout"),
    (10, "info", "a", 50, "request served"),
    (5, "warn", "b", 60, "slow request"),
];

fn now_millis() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// A fresh one-shard index of [`LINES`] in Edgewit, named `prefix` and the time.
pub async fn logs_index(prefix: &str) -> String {
    let name = format!("{prefix}-{}", now_millis());
    let client = Client::new();
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "@timestamp": {"type": "date"}, "level": {"type": "keyword"}, "service": {"type": "keyword"},
            "latency": {"type": "long"}, "message": {"type": "text"},
        }},
    });
    let created = client
        .put(format!("{}/{name}", base_url()))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    let now = now_millis();
    let mut bulk = String::new();
    for (ago, level, service, latency, message) in LINES {
        let doc = json!({
            "@timestamp": now - ago * MINUTE, "level": level, "service": service, "latency": latency,
            "message": message,
        });
        writeln!(bulk, "{{\"index\":{{}}}}\n{doc}").unwrap();
    }
    let indexed = client
        .post(format!("{}/{name}/_bulk?refresh=true", base_url()))
        .header("content-type", "application/x-ndjson")
        .body(bulk)
        .send()
        .await
        .unwrap();
    assert_eq!(indexed.status(), StatusCode::OK);
    name
}

pub async fn delete_index(name: &str) {
    let _ = Client::new()
        .delete(format!("{}/{name}", base_url()))
        .send()
        .await;
}
