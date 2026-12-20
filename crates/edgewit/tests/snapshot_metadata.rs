//! A snapshot request's user `metadata` and its boolean flags, as OpenSearch reads them: the metadata is kept with the
//! snapshot and shown wherever the snapshot is, and `true` or `false` may come as strings, as snapshot management
//! sends them.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A single node with an `fs` repository `backups` and an index `logs`.
async fn node() -> (TestServer, TempDir, TempDir) {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "b"}}))
        .await
        .assert_status_ok();
    server.put("/logs").await.assert_status_ok();
    (server, data, repo)
}

#[tokio::test]
async fn metadata_is_kept_with_the_snapshot() {
    let (server, _data, _repo) = node().await;
    let metadata = json!({"sm_policy": "daily", "taken_by": "test"});
    let taken: Value = server
        .put("/_snapshot/backups/s1?wait_for_completion=true")
        .json(&json!({"metadata": metadata, "include_global_state": "false", "partial": "true"}))
        .await
        .json();
    assert_eq!(taken["snapshot"]["metadata"], metadata, "{taken}");
    assert_eq!(taken["snapshot"]["include_global_state"], false, "{taken}");

    let listed: Value = server.get("/_snapshot/backups/s1").await.json();
    assert_eq!(listed["snapshots"][0]["metadata"], metadata, "{listed}");

    server
        .put("/_snapshot/backups/s2?wait_for_completion=true")
        .await
        .assert_status_ok();
    let plain: Value = server.get("/_snapshot/backups/s2").await.json();
    assert!(
        plain["snapshots"][0].get("metadata").is_none(),
        "no metadata, no field: {plain}"
    );
}

#[rstest]
#[case::metadata_no_object(
    json!({"metadata": "daily"}),
    "illegal_argument_exception",
    "malformed metadata, should be an object"
)]
#[case::metadata_too_large(
    json!({"metadata": {"k": "x".repeat(1020)}}),
    "action_request_validation_exception",
    "Validation Failed: 1: metadata must be smaller than 1024 bytes, but was [1028];"
)]
#[case::flag_no_boolean(
    json!({"include_global_state": "yes"}),
    "illegal_argument_exception",
    "Could not convert [include_global_state] to boolean"
)]
#[case::partial_no_boolean(
    json!({"partial": 1}),
    "illegal_argument_exception",
    "Could not convert [partial] to boolean"
)]
#[tokio::test]
async fn a_malformed_request_is_refused(
    #[case] body: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let (server, _data, _repo) = node().await;
    let refused = server
        .put("/_snapshot/backups/s1?wait_for_completion=true")
        .json(&body)
        .expect_failure()
        .await;
    refused.assert_status_bad_request();
    let error: Value = refused.json();
    assert_eq!(error["error"]["type"], kind, "{error}");
    assert_eq!(error["error"]["reason"], reason, "{error}");
}

#[tokio::test]
async fn ignore_unavailable_may_be_a_string() {
    let (server, _data, _repo) = node().await;
    let taken: Value = server
        .put("/_snapshot/backups/s1?wait_for_completion=true")
        .json(&json!({"indices": "logs,missing", "ignore_unavailable": "true"}))
        .await
        .json();
    assert_eq!(taken["snapshot"]["indices"], json!(["logs"]), "{taken}");
}
