//! `GET /_recovery` and `GET /{index}/_recovery` on a node outside a cluster (ADR 0053): every primary recovered from
//! a store.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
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
