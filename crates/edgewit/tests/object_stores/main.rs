//! Snapshot repositories in object stores (ADR 0069 to 0071), each against a fake service that checks every request's
//! credentials: snapshots are written under `base_path`, listed over several pages, restored, verified and deleted.

mod azure;
mod gcs;
mod remote_store;
mod s3;
mod searchable;
mod url;

use std::{fmt::Write as _, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_objectstore::Remote;
use serde_json::{Value, json};
use tempfile::TempDir;

/// More snapshots than fit in one page of a fake's listing.
const SNAPSHOTS: [&str; 4] = ["first", "second", "third", "fourth"];

/// A single node that opens repositories with `remote`, and `logs` with three documents in two shards.
async fn node(remote: Remote) -> (TestServer, TempDir) {
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().set_remote(Arc::new(remote));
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

/// Registers the repository `cloud` as `repository` (`type` and `settings`), then takes, lists, restores, verifies and
/// deletes snapshots in it. `stored` lists the names the fake holds; `base` is where the repository's are.
async fn round_trip(
    server: &TestServer,
    repository: &Value,
    stored: impl Fn() -> Vec<String>,
    base: &str,
) {
    server
        .put("/_snapshot/cloud")
        .json(repository)
        .await
        .assert_status_ok();
    let registered: Value = server.get("/_snapshot/cloud").await.json();
    assert_eq!(
        registered["cloud"]["type"], repository["type"],
        "{registered}"
    );
    for name in SNAPSHOTS {
        let taken: Value = server
            .put(&format!("/_snapshot/cloud/{name}?wait_for_completion=true"))
            .await
            .json();
        assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
    }
    assert!(
        stored().contains(&format!("{base}/first/snapshot.json")),
        "the snapshot is in the store, under base_path: {:?}",
        stored()
    );
    let listed: Value = server.get("/_snapshot/cloud/_all").await.json();
    let names: Vec<&str> = listed["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|snapshot| snapshot["snapshot"].as_str())
        .collect();
    assert_eq!(names, SNAPSHOTS, "{listed}");
    let status: Value = server.get("/_snapshot/cloud/first/_status").await.json();
    assert_eq!(
        status["snapshots"][0]["shards_stats"]["done"], 2,
        "{status}"
    );

    server.delete("/logs").await.assert_status_ok();
    server
        .post("/_snapshot/cloud/second/_restore?wait_for_completion=true")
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
    for name in SNAPSHOTS {
        server
            .delete(&format!("/_snapshot/cloud/{name}"))
            .await
            .assert_status_ok();
    }
    let left = stored();
    assert!(
        left.iter()
            .all(|name| name.starts_with(&format!("{base}/_blobs/"))),
        "only chunks within the grace period are left: {left:?}"
    );
}

/// The `repository_exception` reason a node gives for registering `cloud` as `repository`.
async fn refused(server: &TestServer, repository: &Value) -> String {
    let refused = server
        .put("/_snapshot/cloud")
        .json(repository)
        .expect_failure()
        .await;
    assert_eq!(refused.status_code(), 500);
    let error = refused.json::<Value>()["error"].clone();
    assert_eq!(error["type"], "repository_exception", "{error}");
    error["reason"].as_str().unwrap_or_default().to_owned()
}
