//! `GET /_cluster/pending_tasks` on a node outside a cluster (ADR 0061): it applies each change as it comes, so
//! nothing is ever pending.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

#[rstest]
#[tokio::test]
async fn a_single_node_has_no_pending_tasks(server: AppServer) {
    let body: Value = server.get("/_cluster/pending_tasks").await.json();
    assert_eq!(body, json!({"tasks": []}));
    let rows: Value = server.get("/_cat/pending_tasks?format=json").await.json();
    assert_eq!(rows, json!([]));
    let health: Value = server.get("/_cluster/health").await.json();
    assert_eq!(health["number_of_pending_tasks"], 0);
    assert_eq!(health["task_max_waiting_in_queue_millis"], 0);
}

#[rstest]
#[tokio::test]
async fn an_unknown_parameter_is_a_400(server: AppServer) {
    let answer = server
        .get("/_cluster/pending_tasks?level=shards")
        .expect_failure()
        .await;
    answer.assert_status(StatusCode::BAD_REQUEST);
    let body: Value = answer.json();
    assert_eq!(
        body["error"]["type"], "illegal_argument_exception",
        "{body}"
    );
}
