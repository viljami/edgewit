//! A repository with a file missing or damaged (ADR 0171): a restore gives back every document or says what is wrong and
//! leaves nothing behind, and one bad snapshot does not take the others with it.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A node with the indices `a` (one document) and `logs` (two shards, 40 documents), in the snapshot `one` of `backups`,
/// and the repository's directory.
async fn node() -> (TestServer, PathBuf, [TempDir; 2]) {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    let two = json!({"settings": {"number_of_shards": 2}});
    server.put("/logs").json(&two).await.assert_status_ok();
    let mut bulk = "{\"index\":{\"_index\":\"a\",\"_id\":\"1\"}}\n{\"n\":1}\n".to_owned();
    for n in 0..40 {
        let _ = write!(
            bulk,
            "{{\"index\":{{\"_index\":\"logs\",\"_id\":\"{n}\"}}}}\n{{\"n\":{n}}}\n"
        );
    }
    let written = server
        .post("/_bulk")
        .text(bulk)
        .content_type("application/json")
        .await;
    assert_eq!(written.json::<Value>()["errors"], false);
    let backups = json!({"type": "fs", "settings": {"location": "b"}});
    let registered = server.put("/_snapshot/backups").json(&backups).await;
    registered.assert_status_ok();
    snapshot(&server, "one").await;
    let dir = repo.path().join("b");
    (server, dir, [data, repo])
}

async fn snapshot(server: &TestServer, name: &str) {
    let path = format!("/_snapshot/backups/{name}?wait_for_completion=true");
    let taken: Value = server.put(&path).await.json();
    assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
}

/// Restores every index of `one` as `copy-<name>`.
async fn restore(server: &TestServer, partial: bool) -> (u16, Value) {
    let body = json!({"rename_pattern": "^", "rename_replacement": "copy-", "partial": partial});
    let answer = server
        .post("/_snapshot/backups/one/_restore?wait_for_completion=true")
        .json(&body)
        .await;
    (answer.status_code().as_u16(), answer.json())
}

async fn copies(server: &TestServer) -> usize {
    let found: Value = server.get("/copy-*").await.json();
    found.as_object().unwrap().len()
}

/// The chunk that the second shard of `logs` starts with.
fn chunk(dir: &Path) -> PathBuf {
    let list = fs::read(dir.join("one/indices/logs/1.blobs.json")).unwrap();
    let list: Value = serde_json::from_slice(&list).unwrap();
    let id = list["blobs"][0].as_str().unwrap();
    dir.join(format!("_blobs/{id}.json"))
}

fn cut(path: &Path) {
    let bytes = fs::read(path).unwrap();
    fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
}

fn flip(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    fs::write(path, bytes).unwrap();
}

fn remove(path: &Path) {
    fs::remove_file(path).unwrap();
}

#[rstest]
#[case::a_chunk_cut_short(chunk, cut, "is damaged")]
#[case::a_chunk_with_a_wrong_bit(chunk, flip, "is damaged")]
#[case::a_chunk_that_is_gone(chunk, remove, "is missing")]
#[case::a_list_cut_short(|dir: &Path| dir.join("one/indices/logs/1.blobs.json"), cut, "damaged")]
#[case::a_shard_that_is_gone(
    |dir: &Path| dir.join("one/indices/logs/1.blobs.json"),
    remove,
    "index [logs] wasn't fully snapshotted - cannot restore"
)]
#[case::the_description(|dir: &Path| dir.join("one/snapshot.json"), cut, "[backups:one] the snapshot's description")]
#[tokio::test]
async fn a_restore_that_cannot_be_whole_fails_and_leaves_nothing(
    #[case] file: fn(&Path) -> PathBuf,
    #[case] damage: fn(&Path),
    #[case] reason: &str,
) {
    let (server, dir, _dirs) = node().await;
    damage(&file(&dir));

    let (status, answer) = restore(&server, false).await;

    assert_eq!(status, 500, "{answer}");
    let said = answer["error"]["reason"].as_str().unwrap();
    assert!(said.contains(reason), "{said}");
    assert_eq!(copies(&server).await, 0);
}

#[tokio::test]
async fn partial_restores_what_is_there_and_counts_the_rest_as_failed() {
    let (server, dir, _dirs) = node().await;
    remove(&dir.join("one/indices/logs/1.blobs.json"));

    let (status, answer) = restore(&server, true).await;

    assert_eq!(status, 200, "{answer}");
    let shards = json!({"total": 3, "failed": 1, "successful": 2});
    assert_eq!(answer["snapshot"]["shards"], shards);
    server.post("/copy-*/_refresh").await.assert_status_ok();
    let count: Value = server.get("/copy-logs/_count").await.json();
    let left = count["count"].as_u64().unwrap();
    assert!((1..40).contains(&left), "{left} documents");
}

#[tokio::test]
async fn a_snapshot_with_a_damaged_description_can_be_deleted_and_the_next_one_restores() {
    let (server, dir, _dirs) = node().await;
    snapshot(&server, "two").await;
    cut(&dir.join("one/snapshot.json"));

    server
        .delete("/_snapshot/backups/one")
        .await
        .assert_status_ok();

    let listed: Value = server.get("/_snapshot/backups/_all").await.json();
    assert_eq!(listed["snapshots"][0]["snapshot"], "two", "{listed}");
    let whole = server
        .post("/_snapshot/backups/two/_restore?wait_for_completion=true")
        .json(&json!({"rename_pattern": "^", "rename_replacement": "copy-"}))
        .await;
    whole.assert_status_ok();
    server.post("/copy-*/_refresh").await.assert_status_ok();
    let count: Value = server.get("/copy-*/_count").await.json();
    assert_eq!(count["count"], 41);
}
