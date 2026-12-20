//! Snapshots on a single node (ADR 0025): an `fs` repository under `path.repo`, a snapshot of an index, and its
//! restore under the same or a new name.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A recovered single node whose `path.repo` is a temp dir, with `logs` holding three documents.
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
        .put("/logs")
        .json(&json!({
            "settings": {"number_of_shards": 2},
            "mappings": {"properties": {"n": {"type": "long"}}},
            "aliases": {"current": {}},
        }))
        .await
        .assert_status_ok();
    let bulk = (1..=3)
        .map(|n| {
            format!(
                "{}\n{}\n",
                json!({"index": {"_id": n.to_string()}}),
                json!({"n": n})
            )
        })
        .collect::<Vec<_>>()
        .concat();
    server
        .post("/logs/_bulk?refresh=true")
        .text(bulk)
        .content_type("application/json")
        .await
        .assert_status_ok();
    (server, data, repo)
}

#[tokio::test]
async fn a_snapshot_restores_under_its_own_name_or_a_new_one() {
    let (server, _data, repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let taken: Value = server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .json();
    assert_eq!(taken["snapshot"]["indices"], json!(["logs"]), "{taken}");
    assert_eq!(
        taken["snapshot"]["shards"],
        json!({"total": 2, "failed": 0, "successful": 2})
    );
    assert!(repo.path().join("nightly/first/snapshot.json").is_file());

    let copy: Value = server
        .post("/_snapshot/backups/first/_restore?wait_for_completion=true")
        .json(&json!({"rename_pattern": "logs", "rename_replacement": "logs-copy", "include_aliases": false}))
        .await
        .json();
    assert_eq!(copy["snapshot"]["indices"], json!(["logs-copy"]), "{copy}");
    let count: Value = server.get("/logs-copy/_count").await.json();
    assert_eq!(count["count"], 3);
    let aliases: Value = server.get("/logs-copy/_alias").await.json();
    assert_eq!(aliases["logs-copy"]["aliases"], json!({}));

    server.delete("/logs").await.assert_status_ok();
    let accepted: Value = server
        .post("/_snapshot/backups/first/_restore")
        .await
        .json();
    assert_eq!(accepted, json!({"accepted": true}));
    let through_alias: Value = server.get("/current/_count").await.json();
    assert_eq!(through_alias["count"], 3);
    let doc: Value = server.get("/logs/_doc/2").await.json();
    assert_eq!(doc["_source"], json!({"n": 2}));
}

#[tokio::test]
async fn snapshots_refuse_what_opensearch_refuses() {
    let (server, _data, _repo) = node().await;
    let outside = server
        .put("/_snapshot/out")
        .json(&json!({"type": "fs", "settings": {"location": "/elsewhere"}}))
        .expect_failure()
        .await;
    assert_eq!(outside.status_code(), 500);
    assert_eq!(
        outside.json::<Value>()["error"]["type"],
        "repository_exception"
    );

    let missing = server.get("/_snapshot/nope").expect_failure().await;
    assert_eq!(missing.status_code(), 404);
    assert_eq!(missing.json::<Value>()["error"]["reason"], "[nope] missing");

    server
        .put("/_snapshot/r")
        .json(&json!({"type": "fs", "settings": {"location": "r"}}))
        .await
        .assert_status_ok();
    server.put("/_snapshot/r/s1").await.assert_status_ok();
    let again = server.put("/_snapshot/r/s1").expect_failure().await;
    assert_eq!(
        again.json::<Value>()["error"]["type"],
        "invalid_snapshot_name_exception"
    );
    let upper = server.put("/_snapshot/r/Upper").expect_failure().await;
    assert_eq!(
        upper.json::<Value>()["error"]["reason"],
        "[r:Upper] Invalid snapshot name [Upper], must be lowercase"
    );
    let gone = server.get("/_snapshot/r/s2").expect_failure().await;
    assert_eq!(
        gone.json::<Value>()["error"]["type"],
        "snapshot_missing_exception"
    );
    let not_in = server
        .post("/_snapshot/r/s1/_restore")
        .json(&json!({"indices": "other"}))
        .expect_failure()
        .await;
    assert_eq!(
        not_in.json::<Value>()["error"]["type"],
        "snapshot_restore_exception"
    );
    server.delete("/_snapshot/r/s1").await.assert_status_ok();
    server.delete("/_snapshot/r").await.assert_status_ok();
}

/// The number of document chunks in the repository at `location`.
fn chunks(location: &std::path::Path) -> usize {
    std::fs::read_dir(location.join("_blobs")).map_or(0, Iterator::count)
}

#[tokio::test]
async fn a_second_snapshot_of_unchanged_shards_writes_no_new_chunks() {
    let (server, _data, repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let location = repo.path().join("nightly");
    server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .assert_status_ok();
    let after_first = chunks(&location);
    assert!(after_first >= 1, "the documents are in chunks");
    server
        .put("/_snapshot/backups/second?wait_for_completion=true")
        .await
        .assert_status_ok();
    assert_eq!(chunks(&location), after_first);

    server
        .delete("/_snapshot/backups/first")
        .await
        .assert_status_ok();
    let restored: Value = server
        .post("/_snapshot/backups/second/_restore?wait_for_completion=true")
        .json(&json!({"rename_pattern": "logs", "rename_replacement": "logs-again"}))
        .await
        .json();
    assert_eq!(
        restored["snapshot"]["indices"],
        json!(["logs-again"]),
        "{restored}"
    );
    let count: Value = server.get("/logs-again/_count").await.json();
    assert_eq!(count["count"], 3);

    // Chunks written within the last hour are kept, since a snapshot being taken may list them.
    let cleaned: Value = server.post("/_snapshot/backups/_cleanup").await.json();
    assert_eq!(
        cleaned,
        json!({"results": {"deleted_bytes": 0, "deleted_blobs": 0}})
    );
    assert_eq!(chunks(&location), after_first);
}

#[tokio::test]
async fn cleaning_up_a_missing_repository_is_a_404() {
    let (server, _data, _repo) = node().await;
    let answer = server
        .post("/_snapshot/nowhere/_cleanup")
        .expect_failure()
        .await;
    answer.assert_status_not_found();
    let body: Value = answer.json();
    assert_eq!(
        body["error"]["type"], "repository_missing_exception",
        "{body}"
    );
}
