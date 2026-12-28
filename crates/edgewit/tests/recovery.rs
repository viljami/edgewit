//! `GET /_recovery` and `GET /{index}/_recovery` on a node outside a cluster (ADR 0053): every primary recovered from
//! a store. And the health of such a node until it has recovered (spec §3 D3).

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use axum_test::TestServer;
use common::{AppServer, server};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};

/// `server` with an index `logs` of two shards, created since the node started.
async fn with_logs(server: &AppServer) {
    server
        .put("/logs")
        .json(&json!({"settings": {"number_of_shards": 2}}))
        .await
        .assert_status_ok();
}

#[rstest]
#[case::all("/_recovery")]
#[case::one_index("/logs/_recovery")]
#[tokio::test]
async fn a_new_index_recovered_each_primary_from_an_empty_store(
    server: AppServer,
    #[case] path: &str,
) {
    with_logs(&server).await;
    let body: Value = server.get(path).await.json();
    let shards = body["logs"]["shards"]
        .as_array()
        .expect("the shards of logs");
    assert_eq!(shards.len(), 2, "{body}");
    for shard in shards {
        assert_eq!(shard["type"], "EMPTY_STORE", "{body}");
        assert_eq!(shard["stage"], "DONE", "{body}");
        assert_eq!(shard["primary"], true, "{body}");
    }
}

#[rstest]
#[tokio::test]
async fn only_active_recoveries_leaves_out_the_finished_ones(server: AppServer) {
    with_logs(&server).await;
    let body: Value = server.get("/_recovery?active_only=true").await.json();
    assert_eq!(body, json!({}));
}

#[rstest]
#[tokio::test]
async fn a_missing_index_is_a_404(server: AppServer) {
    let response = server.get("/missing/_recovery").expect_failure().await;
    response.assert_status(StatusCode::NOT_FOUND);
    let body: Value = response.json();
    assert_eq!(body["error"]["type"], "index_not_found_exception", "{body}");
}

#[rstest]
#[tokio::test]
async fn an_unknown_parameter_is_a_400(server: AppServer) {
    let response = server.get("/_recovery?colour=red").expect_failure().await;
    response.assert_status(StatusCode::BAD_REQUEST);
}

/// Whoever waits for a green node writes to it next, and a node that is still recovering refuses that: with OpenSearch
/// its health is red until then, also when it has no index yet.
#[rstest]
#[case::empty(None)]
#[case::with_an_index(Some("logs"))]
#[tokio::test]
async fn a_node_is_red_until_it_has_recovered(#[case] index: Option<&str>) {
    let dir = tempfile::tempdir().expect("a directory");
    if let Some(index) = index {
        let catalog = Catalog::open(dir.path()).expect("a catalog");
        let engine = Engine::new(Arc::new(catalog), dir.path(), 15 << 20);
        engine.recover().expect("an empty directory");
        let index = engine.new_index(index, b"{}").expect("an index");
        engine.create_index(&index).expect("it is new");
    }
    let catalog = Catalog::open(dir.path()).expect("the catalog");
    let engine = Arc::new(Engine::new(Arc::new(catalog), dir.path(), 15 << 20));
    let server = TestServer::new(edgewit::app(Arc::clone(&engine)));
    let write = || server.put("/other/_doc/1").json(&json!({"n": 1}));
    let health = async || {
        let body: Value = server.get("/_cluster/health").await.json();
        let row: Value = server.get("/_cat/health?format=json").await.json();
        assert_eq!(row[0]["status"], body["status"]);
        body["status"].clone()
    };

    assert_eq!(health().await, "red");
    let waited = server
        .get("/_cluster/health?wait_for_status=yellow&timeout=50ms")
        .expect_failure()
        .await;
    waited.assert_status(StatusCode::REQUEST_TIMEOUT);
    let refused = write().expect_failure().await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);

    engine.recover().expect("the data");

    assert_ne!(health().await, "red");
    write().await.assert_status(StatusCode::CREATED);
}

#[rstest]
#[tokio::test]
async fn a_new_index_had_no_files_to_recover(server: AppServer) {
    with_logs(&server).await;
    let written = server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await;
    written.assert_status(StatusCode::CREATED);
    let path = "/_cat/recovery/logs?format=json&h=type,files_total,bytes_total";
    let rows: Value = server.get(path).await.json();
    let row = json!({"type": "empty_store", "files_total": "0", "bytes_total": "0b"});
    assert_eq!(rows, json!([row, row]));
}
