//! The pipeline APIs through the router.

use std::sync::Arc;

use axum::http::StatusCode;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::json;
use tempfile::TempDir;

/// A server with no indices and no pipelines.
pub(super) fn server() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().expect("data dir");
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).expect("catalog")),
        dir.path(),
        15 << 20,
    );
    engine.recover().expect("recover");
    (TestServer::new(crate::app(Arc::new(engine))), dir)
}

#[tokio::test]
async fn pipelines_are_stored_listed_and_deleted() {
    let (server, _dir) = server();
    let body = json!({"description": "d", "version": 3, "processors": [{"set": {"field": "a", "value": "{{b}}"}}]});
    let put = server.put("/_ingest/pipeline/logs").json(&body).await;
    put.assert_status_ok();
    put.assert_json(&json!({"acknowledged": true}));
    server
        .put("/_ingest/pipeline/other")
        .json(&json!({"processors": []}))
        .await
        .assert_status_ok();

    server
        .get("/_ingest/pipeline/logs")
        .await
        .assert_json(&json!({"logs": body}));
    let all = server
        .get("/_ingest/pipeline")
        .await
        .json::<serde_json::Value>();
    assert_eq!(all.as_object().map(serde_json::Map::len), Some(2));
    let some = server
        .get("/_ingest/pipeline/lo*,nope")
        .await
        .json::<serde_json::Value>();
    assert_eq!(some, json!({"logs": body}));
    let missing = server.get("/_ingest/pipeline/nope").await;
    missing.assert_status(StatusCode::NOT_FOUND);
    missing.assert_json(&json!({}));

    server
        .delete("/_ingest/pipeline/logs")
        .await
        .assert_status_ok();
    let gone = server.delete("/_ingest/pipeline/logs").await;
    gone.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(
        gone.json::<serde_json::Value>()["error"]["reason"],
        "pipeline [logs] is missing"
    );
}

#[tokio::test]
async fn a_refused_pipeline_says_which_processor_and_option() {
    let (server, _dir) = server();
    let refused = server
        .put("/_ingest/pipeline/p")
        .json(&json!({"processors": [{"set": {"value": 1}}]}))
        .await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let cause = &refused.json::<serde_json::Value>()["error"]["root_cause"][0];
    assert_eq!(
        *cause,
        json!({"type": "parse_exception", "reason": "[field] required property is missing",
               "processor_type": "set", "property_name": "field"})
    );
    let empty = server.put("/_ingest/pipeline/p").await;
    empty.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        empty.json::<serde_json::Value>()["error"]["reason"],
        "request body or source parameter is required"
    );
}
