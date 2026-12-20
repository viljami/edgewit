//! `azure` repositories (ADR 0070), against a fake Blob service that checks every Shared Key signature: snapshots are
//! written into a container under `base_path`, listed over several pages, restored, verified and deleted.

mod fake;

use std::{fmt::Write as _, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A single node that opens `azure` repositories with the fake's credentials, and `logs` with three documents.
async fn node() -> (TestServer, TempDir) {
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().set_remote(Arc::new(
        edgewit_objectstore::Remote::default().with_azure(fake::credentials()),
    ));
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    server
        .put("/logs")
        .json(&json!({"settings": {"number_of_shards": 2}}))
        .await
        .assert_status_ok();
    let bulk = (1..=3).fold(String::new(), |mut bulk, n| {
        let _ = writeln!(bulk, "{}", json!({"index": {"_id": n.to_string()}}));
        let _ = writeln!(bulk, "{}", json!({"n": n}));
        bulk
    });
    server
        .post("/logs/_bulk?refresh=true")
        .text(bulk)
        .content_type("application/json")
        .await
        .assert_status_ok();
    (server, data)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_in_an_azure_container_restores() {
    let azure = fake::start().await;
    let (server, _data) = node().await;
    server
        .put("/_snapshot/cloud")
        .json(&json!({"type": "azure", "settings": {
            "container": "backups", "base_path": "edgewit", "endpoint": azure.endpoint,
        }}))
        .await
        .assert_status_ok();
    for name in ["first", "second", "third", "fourth"] {
        let taken: Value = server
            .put(&format!("/_snapshot/cloud/{name}?wait_for_completion=true"))
            .await
            .json();
        assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
    }
    assert!(
        azure
            .blobs
            .lock()
            .unwrap()
            .contains_key("backups/edgewit/first/snapshot.json"),
        "the snapshot is in the container, under base_path"
    );
    let listed: Value = server.get("/_snapshot/cloud/_all").await.json();
    assert_eq!(
        listed["snapshots"].as_array().map(Vec::len),
        Some(4),
        "{listed}"
    );

    server.delete("/logs").await.assert_status_ok();
    server
        .post("/_snapshot/cloud/second/_restore?wait_for_completion=true")
        .await
        .assert_status_ok();
    let count: Value = server.get("/logs/_count").await.json();
    assert_eq!(count["count"], 3, "{count}");

    server
        .post("/_snapshot/cloud/_verify")
        .await
        .assert_status_ok();
    for name in ["first", "second", "third", "fourth"] {
        server
            .delete(&format!("/_snapshot/cloud/{name}"))
            .await
            .assert_status_ok();
    }
    let left: Vec<String> = azure.blobs.lock().unwrap().keys().cloned().collect();
    assert!(
        left.iter()
            .all(|blob| blob.starts_with("backups/edgewit/_blobs/")),
        "only chunks within the grace period are left: {left:?}"
    );
}

#[tokio::test]
async fn an_azure_repository_keeps_no_secret() {
    let (server, _data) = node().await;
    let refused = server
        .put("/_snapshot/cloud")
        .json(&json!({"type": "azure", "settings": {"key": "changeme"}}))
        .expect_failure()
        .await;
    assert_eq!(refused.status_code(), 500);
    let error = refused.json::<Value>()["error"].clone();
    assert_eq!(error["type"], "repository_exception");
    assert_eq!(
        error["reason"],
        "[cloud] setting [key] is insecure: credentials are not repository settings, set AZURE_STORAGE_ACCOUNT \
         and AZURE_STORAGE_KEY on every node"
    );
}
