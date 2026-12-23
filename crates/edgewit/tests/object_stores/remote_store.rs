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

    server.delete("/logs").await.assert_status_ok();
    until(|| stored().is_empty(), "the index leaves the store").await;
}

async fn until(done: impl Fn() -> bool, what: &str) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
