//! `index.blocks.read_only_allow_delete` (ADR 0056): writes to a blocked index are refused with OpenSearch's 429
//! `cluster_block_exception`, deletes go on, and removing the setting lifts the block.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const REASON: &str = "index [logs] blocked by: [TOO_MANY_REQUESTS/12/disk usage exceeded flood-stage watermark, \
                      index has read-only-allow-delete block];";

/// `server` with `logs` holding document `1`, then blocked.
async fn blocked_logs(server: &AppServer) {
    server.put("/logs").await.assert_status_ok();
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
    server
        .put("/logs/_settings")
        .json(&json!({"index.blocks.read_only_allow_delete": true}))
        .await
        .assert_status_ok();
}

#[rstest]
#[tokio::test]
async fn the_block_shows_in_the_index_settings(server: AppServer) {
    blocked_logs(&server).await;
    let settings: Value = server.get("/logs/_settings").await.json();
    assert_eq!(
        settings["logs"]["settings"]["index"]["blocks"]["read_only_allow_delete"], "true",
        "{settings}"
    );
}

#[rstest]
#[tokio::test]
async fn a_write_to_a_blocked_index_is_a_429(server: AppServer) {
    blocked_logs(&server).await;
    let response = server
        .put("/logs/_doc/2")
        .json(&json!({"n": 2}))
        .expect_failure()
        .await;
    response.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let body: Value = response.json();
    assert_eq!(body["error"]["type"], "cluster_block_exception", "{body}");
    assert_eq!(body["error"]["reason"], REASON, "{body}");
    let update = server
        .post("/logs/_update/1")
        .json(&json!({"doc": {"n": 3}}))
        .expect_failure()
        .await;
    update.assert_status(StatusCode::TOO_MANY_REQUESTS);
}

#[rstest]
#[tokio::test]
async fn bulk_refuses_the_writes_and_runs_the_deletes(server: AppServer) {
    blocked_logs(&server).await;
    let lines = [
        json!({"index": {"_index": "logs", "_id": "2"}}),
        json!({"n": 2}),
        json!({"delete": {"_index": "logs", "_id": "1"}}),
    ];
    let body: String = lines.iter().map(|line| line.to_string() + "\n").collect();
    let answer: Value = server
        .post("/_bulk")
        .content_type("application/x-ndjson")
        .text(body)
        .await
        .json();
    assert_eq!(answer["errors"], true, "{answer}");
    assert_eq!(answer["items"][0]["index"]["status"], 429, "{answer}");
    assert_eq!(
        answer["items"][0]["index"]["error"]["reason"], REASON,
        "{answer}"
    );
    assert_eq!(answer["items"][1]["delete"]["status"], 200, "{answer}");
}

#[rstest]
#[tokio::test]
async fn a_delete_goes_on_and_removing_the_block_allows_writes(server: AppServer) {
    blocked_logs(&server).await;
    server.delete("/logs/_doc/1").await.assert_status_ok();
    server
        .put("/logs/_settings")
        .json(&json!({"index.blocks.read_only_allow_delete": null}))
        .await
        .assert_status_ok();
    server
        .put("/logs/_doc/2")
        .json(&json!({"n": 2}))
        .await
        .assert_status(StatusCode::CREATED);
}

#[rstest]
#[tokio::test]
async fn the_block_takes_only_true_or_false(server: AppServer) {
    server.put("/logs").await.assert_status_ok();
    let response = server
        .put("/logs/_settings")
        .json(&json!({"index.blocks.read_only_allow_delete": "yes"}))
        .expect_failure()
        .await;
    response.assert_status(StatusCode::BAD_REQUEST);
}
