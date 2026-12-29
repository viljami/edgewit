//! Remote-backed indices in object stores (ADR 0142): a node that lost its shards has every document again.

use std::{
    fs,
    path::Path,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use axum_test::TestServer;
use edgewit::remote_store::scheduler;
use edgewit_core::{catalog::Catalog, engine::Engine, settings::remote_store::RemoteStore};
use edgewit_objectstore::Remote;
use serde_json::{Value, json};
use tokio::task::AbortHandle;

/// A single node in `data` that keeps its indices in `cloud`, defined as `repository`, until it
/// and its task end.
fn node(
    data: &Path,
    remote: Remote,
    repository: &Value,
) -> (TestServer, AbortHandle, Weak<Engine>) {
    let catalog = Arc::new(Catalog::open(data).unwrap());
    catalog.keep_in(RemoteStore {
        segments: "cloud".to_owned(),
        translog: "cloud".to_owned(),
    });
    let engine = Engine::new(catalog, data, 15 << 20);
    engine.repositories().set_remote(Arc::new(remote));
    let cloud = serde_json::from_value(repository.clone()).unwrap();
    let system = [("cloud".to_owned(), cloud)].into();
    engine.repositories().set_system(system).unwrap();
    engine.recover().unwrap();
    let engine = Arc::new(engine);
    let task = tokio::spawn(scheduler(Arc::clone(&engine), None));
    let left = Arc::downgrade(&engine);
    let server = TestServer::new(edgewit::app(engine));
    (server, task.abort_handle(), left)
}

/// Writes documents, one after the last refresh, loses the node's shards and counts what comes back. `stored` lists
/// the names the fake holds.
pub async fn round_trip(remote: Remote, repository: &Value, stored: impl Fn() -> Vec<String>) {
    let data = tempfile::tempdir().unwrap();
    let (server, task, engine) = node(data.path(), remote.clone(), repository);
    for (id, refresh) in [("1", true), ("2", true), ("3", false)] {
        let path = format!("/logs/_doc/{id}?refresh={refresh}");
        let written = server.put(&path).json(&json!({"n": id})).await;
        assert_eq!(written.status_code(), 201, "{}", written.text());
    }
    drop(server);
    task.abort();
    until(|| engine.strong_count() == 0, "the node ends").await;
    // Its last files may still be written while it is dropped.
    let indices = data.path().join("indices");
    until(|| fs::remove_dir_all(&indices).is_ok(), "the shards go").await;

    let (server, ..) = node(data.path(), remote, repository);
    for id in ["1", "2", "3"] {
        let found: Value = server.get(&format!("/logs/_doc/{id}")).await.json();
        assert_eq!(found["_source"], json!({"n": id}), "{found}");
    }
    let stats: Value = server.get("/_remotestore/stats/logs/0").await.json();
    let shard = &stats["indices"]["logs"]["shards"]["0"][0];
    let restored = &shard["translog"]["download"]["total_downloads"]["succeeded"];
    assert_eq!(restored, 1, "{stats}");

    shows_what_is_kept(&server).await;

    server.delete("/logs").await.assert_status_ok();
    until(|| stored().is_empty(), "the index leaves the store").await;
}

/// `logs` has three documents, all of them in the repository.
async fn shows_what_is_kept(server: &TestServer) {
    server
        .put("/logs/_doc/4")
        .json(&json!({"n": 4}))
        .await
        .assert_status_success();
    let answer: Value = server.get("/_remotestore/metadata/logs").await.json();
    assert_eq!(
        answer["_shards"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    let shard = &answer["indices"]["logs"]["shards"]["0"][0];
    assert_eq!(
        (&shard["index"], &shard["shard"]),
        (&json!("logs"), &json!(0))
    );

    let newest = shard["latest_segment_metadata_filename"].as_str().unwrap();
    let commit = &shard["available_segment_metadata_files"][newest];
    let point = &commit["replication_checkpoint"];
    let (term, next) = newest.split_once('-').unwrap();
    assert_eq!(point["primary_term"].to_string(), term);
    assert_eq!(point["next_seq_no"].to_string(), next);
    let files = commit["files"].as_object().unwrap();
    assert!(!files.is_empty());
    for (name, file) in files {
        let original = file["original_name"].as_str().unwrap();
        assert!(name.ends_with(&format!("-{original}")), "{name}: {file}");
    }
    let sum: u64 = files.values().filter_map(|f| f["length"].as_u64()).sum();
    assert_eq!(point["length"], sum);

    let newest = shard["latest_translog_metadata_filename"].as_str().unwrap();
    let parts = &shard["available_translog_metadata_files"];
    let part = &parts[newest];
    // The document written last, which no commit holds yet.
    assert_eq!(
        (&part["min_seq_no"], &part["max_seq_no"]),
        (&json!(3), &json!(3))
    );
    assert_eq!(newest, format!("{}/3-3", part["primary_term"]));

    let none: Value = server.get("/_remotestore/metadata/logs/7").await.json();
    assert_eq!(
        none["indices"]["logs"]["shards"]["7"],
        json!([{
            "index": "logs", "shard": 7,
            "available_segment_metadata_files": {}, "available_translog_metadata_files": {},
        }])
    );
}

async fn until(done: impl Fn() -> bool, what: &str) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
