//! Index rollup jobs where only Edgewit can be checked: a continuous job on the shared server, which rolls up each
//! hour once it has closed, and jobs surviving a `kill -9` on a node of their own (T-142, ADR 0013).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    node::Node,
};
use edgewit_e2e::base_url;

const HOUR: i64 = 3_600_000;

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// An hourly job on `source` by sensor `s`, counting `v`, run every `unit`.
fn job(source: &str, target: &str, unit: &str, continuous: bool) -> Value {
    json!({"rollup": {
        "source_index": source, "target_index": target, "description": "hourly", "continuous": continuous,
        "schedule": {"interval": {"period": 1, "unit": unit}}, "page_size": 100,
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}, {"terms": {"source_field": "s"}}],
        "metrics": [{"source_field": "v", "metrics": [{"value_count": {}}]}]
    }})
}

async fn call(method: Method, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
    let mut request = Client::new().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request.send().await.unwrap();
    (response.status(), response.json().await.unwrap())
}

async fn index(source: &str, at: i64) {
    let doc = json!({"t": at, "s": "a", "v": 1});
    let (status, answer) = call(
        Method::POST,
        &format!("/{source}/_doc?refresh=true"),
        Some(&doc),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// The total `value_count` of `v` on `index`.
async fn counted(index: &str) -> Value {
    let body = json!({"size": 0, "aggs": {"n": {"value_count": {"field": "v"}}}});
    let (status, answer) = call(Method::POST, &format!("/{index}/_search"), Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["aggregations"]["n"]["value"].clone()
}

#[tokio::test]
async fn a_continuous_job_rolls_up_each_hour_once_it_has_closed() {
    let source = unique_name("rollup-live");
    let target = format!("{source}-h");
    let mappings = json!({"mappings": {"properties": {"t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "long"}}}});
    assert_eq!(
        put_index(&source, Some(&mappings)).await.status(),
        StatusCode::OK
    );
    let hour = now_ms() / HOUR * HOUR;
    for at in [
        hour - 3 * HOUR,
        hour - 2 * HOUR + 5,
        hour - 2 * HOUR + 9,
        hour - 1,
    ] {
        index(&source, at).await;
    }
    // Still open: not rolled up until the hour ends.
    index(&source, hour + 1).await;

    let id = unique_name("rollup-live");
    let (status, created) = call(
        Method::PUT,
        &format!("/_plugins/_rollup/jobs/{id}"),
        Some(&job(&source, &target, "Seconds", true)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let mut metadata = Value::Null;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        metadata = call(
            Method::GET,
            &format!("/_plugins/_rollup/jobs/{id}/_explain"),
            None,
        )
        .await
        .1[&id]["rollup_metadata"]
            .clone();
        if metadata["continuous"]["next_window_start_time"].as_i64() >= Some(hour) {
            break;
        }
    }
    assert_eq!(metadata["status"], "started", "{metadata}");
    let window = &metadata["continuous"];
    assert!(
        window["next_window_start_time"].as_i64() >= Some(hour),
        "{metadata}"
    );
    assert_eq!(
        window["next_window_end_time"].as_i64().unwrap()
            - window["next_window_start_time"].as_i64().unwrap(),
        HOUR
    );
    assert_eq!(counted(&target).await, 4);
    assert_eq!(counted(&source).await, 5);
    let (_, read) = call(Method::GET, &format!("/_plugins/_rollup/jobs/{id}"), None).await;
    assert_eq!(
        read["rollup"]["enabled"], true,
        "a continuous job keeps running"
    );

    call(
        Method::DELETE,
        &format!("/_plugins/_rollup/jobs/{id}"),
        None,
    )
    .await;
    delete_index_quietly(&target).await;
    delete_index_quietly(&source).await;
}

#[tokio::test]
async fn rollup_jobs_survive_kill_9() {
    let mut node = Node::start("rollups").await;
    let mappings = json!({"mappings": {"properties": {"t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "long"}}}});
    node.ok(Method::PUT, "/src", Some(&mappings)).await;
    let (status, created) = node
        .send(
            Method::PUT,
            "/_plugins/_rollup/jobs/kept",
            Some(&job("src", "dst", "Hours", false)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    node.ok(Method::POST, "/_plugins/_rollup/jobs/kept/_stop", None)
        .await;
    let before = node
        .ok(Method::GET, "/_plugins/_rollup/jobs/kept", None)
        .await;
    let (status, _) = node
        .send(
            Method::PUT,
            "/_plugins/_rollup/jobs/gone",
            Some(&job("src", "dst2", "Hours", false)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    node.ok(Method::DELETE, "/_plugins/_rollup/jobs/gone", None)
        .await;

    node.restart(true).await;

    assert_eq!(
        node.ok(Method::GET, "/_plugins/_rollup/jobs/kept", None)
            .await,
        before
    );
    let (status, _) = node
        .send(Method::GET, "/_plugins/_rollup/jobs/gone", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let listed = node.ok(Method::GET, "/_plugins/_rollup/jobs", None).await;
    assert_eq!(listed["total_rollups"], 1, "{listed}");
}
