//! Asynchronous searches (ADR 0320) on one node, where the comparison with OpenSearch does not reach: a search that is
//! stopped, the limits of a node, and a node that starts again.

#[path = "common/slow.rs"]
mod slow;

use std::{sync::Arc, time::Duration};

use axum_test::{TestResponse, TestServer};
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

const API: &str = "/_plugins/_asynchronous_search";

/// A node on `data`.
fn node(data: &TempDir) -> TestServer {
    let catalog = Arc::new(Catalog::open(data.path()).expect("the catalog"));
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().expect("the indices");
    let searches = edgewit::async_search::AsyncSearches::load(data.path(), "n1");
    let node = Node {
        async_searches: Arc::new(searches.expect("the kept results")),
        ..Node::default()
    };
    TestServer::new(edgewit::app_with(Arc::new(engine), Arc::new(node)))
}

/// A node with the document `1` in `logs`.
async fn with_logs(data: &TempDir) -> TestServer {
    let server = node(data);
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
    server
}

/// A node whose searches of `slow` take long.
async fn with_slow(data: &TempDir) -> TestServer {
    let server = node(data);
    let written: Value = server
        .post("/slow/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(slow::documents().into())
        .await
        .json();
    assert_eq!(written["errors"], false);
    server
}

/// Submits `body` to `target`, an index and parameters.
async fn submit(server: &TestServer, target: (&str, &str), body: &str) -> TestResponse {
    let (index, query) = target;
    server
        .post(&format!("/{index}{API}?{query}"))
        .content_type("application/json")
        .bytes(body.to_owned().into())
        .await
}

fn path(answer: &Value) -> String {
    format!("{API}/{}", answer["id"].as_str().expect("an id"))
}

async fn set(server: &TestServer, name: &str, value: Value) {
    let setting = format!("plugins.asynchronous_search.{name}");
    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {setting: value}}))
        .await
        .assert_status_ok();
}

async fn count(server: &TestServer, name: &str) -> u64 {
    let stats: Value = server.get(&format!("{API}/stats")).await.json();
    let nodes = stats["nodes"].as_object().expect("nodes");
    let node = nodes.values().next().expect("the node");
    node["asynchronous_search_stats"][name]
        .as_u64()
        .expect("a count")
}

async fn until(server: &TestServer, name: &str, expected: u64) {
    for _ in 0..200 {
        if count(server, name).await == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{name} is {}", count(server, name).await);
}

#[tokio::test]
async fn a_search_that_runs_is_shown_and_stops_when_deleted_or_abandoned() {
    let data = tempfile::tempdir().expect("a directory");
    let server = with_slow(&data).await;
    let search = slow::search(&json!({}));

    let running: Value = submit(
        &server,
        ("slow", "wait_for_completion_timeout=0ms"),
        &search,
    )
    .await
    .json();
    assert_eq!(running["state"], "RUNNING", "{running}");
    assert_eq!(running["response"]["_shards"]["total"], 1, "{running}");
    assert_eq!(count(&server, "running_current").await, 1);
    let path = path(&running);
    let shown: Value = server.get(&path).await.json();
    assert_eq!(shown["state"], "RUNNING", "{shown}");

    let waiting = server.get(&format!("{path}?wait_for_completion_timeout=1m"));
    let deleting = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        server.delete(&path).await
    };
    let (late, gone) = tokio::join!(waiting, deleting);
    assert_eq!(gone.json::<Value>(), json!({"acknowledged": true}));
    late.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(count(&server, "running_current").await, 0);
    assert_eq!(count(&server, "cancelled").await, 1);

    let target = ("slow", "wait_for_completion_timeout=1m");
    let left = tokio::time::timeout(Duration::from_millis(100), submit(&server, target, &search));
    assert!(left.await.is_err(), "it is slow");
    until(&server, "cancelled", 2).await;
    assert_eq!(count(&server, "running_current").await, 0);
}

#[tokio::test]
async fn a_search_that_runs_for_too_long_is_gone() {
    let data = tempfile::tempdir().expect("a directory");
    let server = with_slow(&data).await;
    set(&server, "max_search_running_time", json!("100ms")).await;

    let target = (
        "slow",
        "keep_on_completion=true&wait_for_completion_timeout=1m",
    );
    let answer = submit(&server, target, &slow::search(&json!({}))).await;

    answer.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(count(&server, "cancelled").await, 1);
}

#[rstest]
#[case::searches("node_concurrent_running_searches", json!(0), "", StatusCode::TOO_MANY_REQUESTS)]
#[case::keep_alive("max_keep_alive", json!("1h"), "keep_alive=61m", StatusCode::BAD_REQUEST)]
#[case::the_longest("max_keep_alive", json!("1h"), "keep_alive=60m", StatusCode::OK)]
#[case::wait("max_wait_for_completion_timeout", json!("1s"), "wait_for_completion_timeout=2s", StatusCode::BAD_REQUEST)]
#[tokio::test]
async fn a_setting_limits_the_searches(
    #[case] name: &str,
    #[case] value: Value,
    #[case] query: &str,
    #[case] expected: StatusCode,
) {
    let data = tempfile::tempdir().expect("a directory");
    let server = with_logs(&data).await;
    set(&server, name, value).await;

    let answer = submit(&server, ("logs", query), "{}").await;

    answer.assert_status(expected);
}

#[tokio::test]
async fn a_result_is_read_after_a_restart() {
    let data = tempfile::tempdir().expect("a directory");
    let server = with_logs(&data).await;
    let answer: Value = submit(
        &server,
        (
            "logs",
            "keep_on_completion=true&wait_for_completion_timeout=10s",
        ),
        r#"{"aggs": {"n#most": {"max": {"field": "n"}}}}"#,
    )
    .await
    .json();
    assert_eq!(answer["state"], "PERSISTING", "{answer}");
    until(&server, "persisted", 1).await;
    drop(server);
    // The name has no type in front: the search did not ask for `typed_keys`.
    assert_eq!(
        answer["response"]["aggregations"]["n#most"]["value"], 1.0,
        "{answer}"
    );

    let read: Value = node(&data).get(&path(&answer)).await.json();

    assert_eq!(read["state"], "STORE_RESIDENT", "{read}");
    assert_eq!(read["response"], answer["response"]);
    assert_eq!(
        read["expiration_time_in_millis"],
        answer["expiration_time_in_millis"]
    );
}
