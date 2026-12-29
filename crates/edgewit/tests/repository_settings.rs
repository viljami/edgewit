//! What the settings of a snapshot repository do (ADR 0469). OpenSearch's answers were read from 3.10.1 with a
//! `path.repo`, which the server that the compat tests compare with has not.

use std::{path::Path, sync::Arc, time::Instant};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A node whose `path.repo` is `repo`, with one document in `logs`.
async fn node(data: &Path, repo: &Path) -> TestServer {
    let catalog = Arc::new(Catalog::open(data).unwrap());
    let engine = Engine::new(catalog, data, 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await
        .assert_status_success();
    server
}

async fn register(server: &TestServer, name: &str, settings: Value) {
    server
        .put(&format!("/_snapshot/{name}"))
        .json(&json!({"type": "fs", "settings": settings}))
        .await
        .assert_status_ok();
}

fn dirs() -> (TempDir, TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

/// Two clusters that share a repository: one writes into it, the other reads.
async fn two_clusters() -> (TestServer, TestServer, [TempDir; 3]) {
    let ((data, repo), other) = (dirs(), tempfile::tempdir().unwrap());
    let writer = node(data.path(), repo.path()).await;
    let reader = node(other.path(), repo.path()).await;
    register(&writer, "shared", json!({"location": "shared"})).await;
    writer
        .put("/_snapshot/shared/s1?wait_for_completion=true")
        .await
        .assert_status_ok();
    register(
        &reader,
        "shared",
        json!({"location": "shared", "readonly": true}),
    )
    .await;
    (writer, reader, [data, repo, other])
}

fn files(dir: &Path) -> Vec<(std::path::PathBuf, u64)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let metadata = entry.metadata().unwrap();
        if metadata.is_dir() {
            found.extend(files(&entry.path()));
        } else {
            found.push((entry.path(), metadata.len()));
        }
    }
    found.sort();
    found
}

#[rstest]
#[case::create("PUT", "s2", "cannot create snapshot in a readonly repository")]
#[case::create_and_wait(
    "PUT",
    "s2?wait_for_completion=true",
    "cannot create snapshot in a readonly repository"
)]
#[case::clone(
    "PUT",
    "s1/_clone/s3",
    "cannot create snapshot in a readonly repository"
)]
#[case::delete("DELETE", "s1", "cannot delete snapshot from a readonly repository")]
#[case::cleanup("POST", "_cleanup", "cannot run cleanup on readonly repository")]
#[tokio::test]
async fn a_read_only_repository_is_not_changed(
    #[case] method: &str,
    #[case] path: &str,
    #[case] why: &str,
) {
    let (_writer, reader, dirs) = two_clusters().await;
    let before = files(dirs[1].path());
    let answer = reader
        .method(
            method.parse().unwrap(),
            &format!("/_snapshot/shared/{path}"),
        )
        .json(&json!({"indices": "logs"}))
        .await;
    answer.assert_status(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let error = json!({"type": "repository_exception", "reason": format!("[shared] {why}")});
    let body: Value = answer.json();
    assert_eq!(body["error"]["root_cause"], json!([error]));
    assert_eq!(body["error"]["type"], error["type"]);
    assert_eq!(body["error"]["reason"], error["reason"]);
    assert_eq!(files(dirs[1].path()), before);
}

#[tokio::test]
async fn a_read_only_repository_is_read() {
    let (_writer, reader, dirs) = two_clusters().await;
    let before = files(dirs[1].path());
    let all: Value = reader.get("/_snapshot/shared/_all").await.json();
    assert_eq!(all["snapshots"][0]["snapshot"], "s1");
    let verified: Value = reader.post("/_snapshot/shared/_verify").await.json();
    assert_eq!(verified["nodes"].as_object().unwrap().len(), 1);
    let missing = reader.delete("/_snapshot/shared/nope").await;
    missing.assert_status_not_found();
    assert_eq!(
        missing.json::<Value>()["error"]["reason"],
        "[shared:nope] is missing"
    );
    reader
        .post("/_snapshot/shared/s1/_restore?wait_for_completion=true")
        .json(&json!({"indices": "logs", "rename_pattern": "logs", "rename_replacement": "copy"}))
        .await
        .assert_status_ok();
    reader.get("/copy/_doc/1").await.assert_status_ok();
    assert_eq!(files(dirs[1].path()), before);
    register(
        &reader,
        "shared",
        json!({"location": "shared", "readonly": false}),
    )
    .await;
    reader
        .delete("/_snapshot/shared/s1")
        .await
        .assert_status_ok();
}

#[tokio::test]
async fn a_read_only_repository_must_be_there() {
    let (data, repo) = dirs();
    let server = node(data.path(), repo.path()).await;
    let body = json!({"type": "fs", "settings": {"location": "none", "readonly": true}});
    let answer = server.put("/_snapshot/r").json(&body).await;
    answer.assert_status(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let error = &answer.json::<Value>()["error"];
    assert_eq!(error["type"], "repository_verification_exception");
    assert_eq!(
        error["reason"],
        "[r] path  is not accessible on cluster-manager node"
    );
    assert_eq!(error["caused_by"]["type"], "no_such_file_exception");
    let reason = error["caused_by"]["reason"].as_str().unwrap();
    assert_eq!(Path::new(reason), repo.path().join("none"));
    server.get("/_snapshot/r").await.assert_status_not_found();
    server
        .put("/_snapshot/r?verify=false")
        .json(&body)
        .await
        .assert_status_ok();
}

/// Takes the snapshot `name` of `logs` and tells how many milliseconds it took.
async fn snapshot(server: &TestServer, name: &str) -> u128 {
    let started = Instant::now();
    server
        .put(&format!("/_snapshot/r/{name}?wait_for_completion=true"))
        .json(&json!({"indices": "logs", "include_global_state": false}))
        .await
        .assert_status_ok();
    started.elapsed().as_millis()
}

#[tokio::test]
async fn snapshots_and_restores_keep_to_their_speed_and_writes_go_on() {
    let (data, repo) = dirs();
    let server = node(data.path(), repo.path()).await;
    let slow = json!({"location": "r", "chunk_size": "1kb", "max_snapshot_bytes_per_sec": "4kb"});
    register(&server, "r", slow).await;
    let bulk: String = (0..100)
        .flat_map(|n| {
            [
                json!({"index": {"_id": n.to_string()}}),
                json!({"n": n, "text": "x".repeat(40)}),
            ]
        })
        .flat_map(|line| [line.to_string(), "\n".to_owned()])
        .collect();
    server
        .post("/logs/_bulk?refresh=true")
        .text(bulk)
        .content_type("application/json")
        .await
        .assert_status_ok();
    // The snapshot has some 10 KB, so it takes two seconds; a write does not wait for it.
    let write = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let started = Instant::now();
        let new = server.put("/logs/_doc/new").json(&json!({"n": 7})).await;
        new.assert_status_success();
        started.elapsed().as_millis()
    };
    let (took, waited) = tokio::join!(snapshot(&server, "s1"), write);
    assert!(took >= 1_500, "the snapshot took {took} ms");
    assert!(waited < 1_000, "the write waited {waited} ms");

    let fast = json!({"location": "r", "max_restore_bytes_per_sec": "4kb"});
    register(&server, "r", fast).await;
    assert!(snapshot(&server, "s2").await < 1_000);
    let started = Instant::now();
    server
        .post("/_snapshot/r/s1/_restore?wait_for_completion=true")
        .json(&json!({"indices": "logs", "rename_pattern": "logs", "rename_replacement": "copy"}))
        .await
        .assert_status_ok();
    let took = started.elapsed().as_millis();
    assert!(took >= 1_500, "the restore took {took} ms");
    server.post("/copy/_refresh").await.assert_status_ok();
    let count: Value = server.get("/copy/_count").await.json();
    assert_eq!(count["count"], 100);
}
