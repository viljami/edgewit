//! `index.data.retention` (spec §4 documented addition, ADR 0012): the settings on the shared server, and the sweep
//! on a container of its own that sweeps every second.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

use crate::{
    container::Container,
    index::{delete_index_quietly, get_index, index_setting, put_index, unique_name},
};

const DAY_MS: u64 = 86_400_000;

fn timestamp_mapping(field: &str) -> Value {
    json!({"properties": {field: {"type": "date"}}})
}

#[tokio::test]
async fn retention_settings_are_stored_and_shown_as_given() {
    let name = unique_name("retention");
    let body = json!({"settings": {"index.data.retention": "7"}, "mappings": timestamp_mapping("@timestamp")});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let index = get_index(&name).await;
    assert_eq!(index_setting(&index, "/data/retention"), "7");
    assert!(
        index.pointer("/settings/index/timestamp_field").is_none(),
        "{index}"
    );
    delete_index_quietly(&name).await;

    let name = unique_name("retention");
    let body = json!({
        "settings": {"index": {"data": {"retention": 30}, "timestamp_field": "ts"}},
        "mappings": timestamp_mapping("ts"),
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let index = get_index(&name).await;
    assert_eq!(index_setting(&index, "/data/retention"), "30");
    assert_eq!(index_setting(&index, "/timestamp_field"), "ts");
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn retention_settings_out_of_range_or_without_a_date_field_are_refused() {
    for (retention, mapping, reason) in [
        (
            "0",
            "@timestamp",
            "Data retention days must be between 1 and 3650",
        ),
        (
            "3651",
            "@timestamp",
            "Data retention days must be between 1 and 3650",
        ),
        (
            "7d",
            "@timestamp",
            "Data retention must be a valid integer representing days",
        ),
        ("7", "ts", "[@timestamp]"),
    ] {
        let name = unique_name("retention");
        let body = json!({"settings": {"index.data.retention": retention}, "mappings": timestamp_mapping(mapping)});
        let response = put_index(&name, Some(&body)).await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "{retention} {mapping}"
        );
        let body: Value = response.json().await.unwrap();
        assert_eq!(
            body["error"]["type"], "illegal_argument_exception",
            "{body}"
        );
        let message = body["error"]["reason"].as_str().unwrap_or_default();
        assert!(message.contains(reason), "{message}");
    }
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

#[tokio::test]
async fn retention_sweep_deletes_expired_documents() {
    let container = Container::start(
        &[
            "-e",
            "EDGEWIT_RETENTION__CHECK_INTERVAL_SECS=1",
            "-p",
            "127.0.0.1::9200",
        ],
        &[],
    )
    .await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    let client = Client::new();
    let body = json!({"settings": {"index.data.retention": "1"}, "mappings": timestamp_mapping("@timestamp")});
    let response = client
        .put(format!("{base}/logs"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let now = now_ms();
    for (id, at) in [("old", now - 10 * DAY_MS), ("new", now)] {
        let response = client
            .put(format!("{base}/logs/_doc/{id}?refresh=true"))
            .json(&json!({"@timestamp": at}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED, "{id}");
    }

    let mut count = Value::Null;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let response = client
            .get(format!("{base}/logs/_count"))
            .send()
            .await
            .unwrap();
        count = response.json::<Value>().await.unwrap()["count"].clone();
        if count == 1 {
            break;
        }
    }
    assert_eq!(count, 1, "the expired document is gone");
    let old = client
        .get(format!("{base}/logs/_doc/old"))
        .send()
        .await
        .unwrap();
    assert_eq!(old.status(), StatusCode::NOT_FOUND);
    let new = client
        .get(format!("{base}/logs/_doc/new"))
        .send()
        .await
        .unwrap();
    assert_eq!(new.status(), StatusCode::OK);
}

async fn put_settings(name: &str, body: &Value) -> (StatusCode, Value) {
    let response = Client::new()
        .put(format!("{}/{name}/_settings", edgewit_e2e::base_url()))
        .json(body)
        .send()
        .await
        .unwrap();
    (response.status(), response.json().await.unwrap())
}

#[tokio::test]
async fn retention_update_sets_lowers_and_removes_it() {
    let name = unique_name("retention-update");
    let body = json!({"mappings": timestamp_mapping("@timestamp")});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let acknowledged = (StatusCode::OK, json!({"acknowledged": true}));
    assert_eq!(
        put_settings(&name, &json!({"index.data.retention": "30"})).await,
        acknowledged
    );
    assert_eq!(
        index_setting(&get_index(&name).await, "/data/retention"),
        "30"
    );

    let (status, body) = put_settings(&name, &json!({"index": {"data": {"retention": "0"}}})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["reason"],
        "Data retention days must be between 1 and 3650"
    );

    let (status, body) = put_settings(&name, &json!({"index.timestamp_field": "x"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let reason = body["error"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("Can't update non dynamic settings [[index.timestamp_field]]"),
        "{reason}"
    );
    assert_eq!(
        index_setting(&get_index(&name).await, "/data/retention"),
        "30"
    );

    assert_eq!(
        put_settings(&name, &json!({"index.data.retention": null})).await,
        acknowledged
    );
    let index = get_index(&name).await;
    assert!(index.pointer("/settings/index/data").is_none(), "{index}");
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn retention_update_needs_the_timestamp_field() {
    let name = unique_name("retention-plain");
    assert_eq!(put_index(&name, None).await.status(), StatusCode::OK);

    let (status, body) = put_settings(&name, &json!({"index.data.retention": "7"})).await;
    let index = get_index(&name).await;
    delete_index_quietly(&name).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    let reason = body["error"]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("[@timestamp]"), "{reason}");
    assert!(index.pointer("/settings/index/data").is_none(), "{index}");
}
