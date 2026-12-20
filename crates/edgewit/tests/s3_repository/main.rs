//! `s3` repositories (ADR 0069), against a fake S3 that checks every signature: a snapshot is written into a bucket
//! under `base_path`, listed, restored, verified, cleaned up and deleted, all through signed requests.

mod fake;

use std::{fmt::Write as _, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A single node that opens `s3` repositories with the fake's credentials, and `logs` with three documents.
async fn node() -> (TestServer, TempDir) {
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine
        .repositories()
        .set_remote(Arc::new(edgewit_objectstore::Remote::with_s3(
            fake::credentials(),
        )));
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
async fn a_snapshot_in_an_s3_bucket_restores() {
    let s3 = fake::start().await;
    let (server, _data) = node().await;
    server
        .put("/_snapshot/cloud")
        .json(&json!({"type": "s3", "settings": {
            "bucket": "backups", "base_path": "edgewit", "endpoint": s3.endpoint, "path_style_access": true,
        }}))
        .await
        .assert_status_ok();
    let repository: Value = server.get("/_snapshot/cloud").await.json();
    assert_eq!(repository["cloud"]["type"], "s3", "{repository}");

    for name in ["first", "second", "third"] {
        let taken: Value = server
            .put(&format!("/_snapshot/cloud/{name}?wait_for_completion=true"))
            .await
            .json();
        assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
    }
    assert!(
        s3.objects
            .lock()
            .unwrap()
            .contains_key("backups/edgewit/first/snapshot.json"),
        "the snapshot is in the bucket, under base_path"
    );
    // More snapshots than one page of the listing.
    let listed: Value = server.get("/_snapshot/cloud/_all").await.json();
    let names: Vec<&Value> = listed["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["snapshot"])
        .collect();
    assert_eq!(
        names,
        [&json!("first"), &json!("second"), &json!("third")],
        "{listed}"
    );
    let status: Value = server.get("/_snapshot/cloud/first/_status").await.json();
    assert_eq!(
        status["snapshots"][0]["shards_stats"]["done"], 2,
        "{status}"
    );

    server.delete("/logs").await.assert_status_ok();
    server
        .post("/_snapshot/cloud/first/_restore?wait_for_completion=true")
        .await
        .assert_status_ok();
    let count: Value = server.get("/logs/_count").await.json();
    assert_eq!(count["count"], 3, "{count}");

    let verified: Value = server.post("/_snapshot/cloud/_verify").await.json();
    assert_eq!(
        verified["nodes"].as_object().map(serde_json::Map::len),
        Some(1),
        "{verified}"
    );
    for name in ["first", "second", "third"] {
        server
            .delete(&format!("/_snapshot/cloud/{name}"))
            .await
            .assert_status_ok();
    }
    let left: Vec<String> = s3.objects.lock().unwrap().keys().cloned().collect();
    assert!(
        left.iter()
            .all(|key| key.starts_with("backups/edgewit/_blobs/")),
        "only chunks within the grace period are left: {left:?}"
    );
}

#[tokio::test]
async fn an_s3_repository_needs_a_bucket_and_keeps_no_secret() {
    let (server, _data) = node().await;
    for (settings, reason) in [
        (json!({}), "[cloud] No bucket defined for s3 repository"),
        (
            json!({"bucket": "b", "secret_key": "changeme"}),
            "[cloud] setting [secret_key] is insecure: credentials are not repository settings, set \
             AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY on every node",
        ),
    ] {
        let refused = server
            .put("/_snapshot/cloud")
            .json(&json!({"type": "s3", "settings": settings}))
            .expect_failure()
            .await;
        assert_eq!(refused.status_code(), 500);
        let error = refused.json::<Value>()["error"].clone();
        assert_eq!(error["type"], "repository_exception");
        assert_eq!(error["reason"], reason);
    }
    server
        .get("/_snapshot/cloud")
        .expect_failure()
        .await
        .assert_status_not_found();
}
