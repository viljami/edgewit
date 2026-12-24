//! A snapshot's global state (ADR 0067): templates, component templates, ingest pipelines, synonyms sets and persistent
//! cluster settings go into a snapshot, and a restore with `include_global_state` puts them back.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A single node whose data and `path.repo` are temp dirs, with an `fs` repository `backups`.
async fn node() -> (TestServer, TempDir, TempDir) {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let node = Node {
        settings: Arc::new(edgewit::cluster_settings::Store::load(data.path()).unwrap()),
        pipelines: Arc::new(edgewit_core::ingest::store::Pipelines::new(data.path())),
        data_dir: data.path().to_owned(),
        ..Node::default()
    };
    let server = TestServer::new(edgewit::app_with(Arc::new(engine), Arc::new(node)));
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "b"}}))
        .await
        .assert_status_ok();
    (server, data, repo)
}

/// Puts the global state the tests snapshot.
async fn global_state(server: &TestServer) {
    for (path, body) in [
        (
            "/_component_template/base",
            json!({"template": {"settings": {"number_of_replicas": 0}}}),
        ),
        (
            "/_index_template/logs",
            json!({"index_patterns": ["logs-*"], "composed_of": ["base"]}),
        ),
        (
            "/_ingest/pipeline/tag",
            json!({"processors": [{"set": {"field": "t", "value": "x"}}]}),
        ),
        (
            "/_synonyms/shop",
            json!({"synonyms_set": [{"id": "tv", "synonyms": "tv, television"}]}),
        ),
        (
            "/_scripts/all",
            json!({"script": {"lang": "mustache", "source": {}}}),
        ),
        (
            "/_cluster/settings",
            json!({"persistent": {"search.max_buckets": "1234"}}),
        ),
    ] {
        server.put(path).json(&body).await.assert_status_ok();
    }
}

/// Removes or changes all of it.
async fn change_global_state(server: &TestServer) {
    for path in [
        "/_index_template/logs",
        "/_component_template/base",
        "/_ingest/pipeline/tag",
        "/_synonyms/shop",
        "/_scripts/all",
    ] {
        server.delete(path).await.assert_status_ok();
    }
    server
        .put("/_cluster/settings")
        .json(&json!({"persistent": {"search.max_buckets": "99"}}))
        .await
        .assert_status_ok();
}

async fn max_buckets(server: &TestServer) -> Value {
    let settings: Value = server
        .get("/_cluster/settings?flat_settings=true")
        .await
        .json();
    settings["persistent"]["search.max_buckets"].clone()
}

#[tokio::test]
async fn a_restore_with_the_global_state_puts_it_back() {
    let (server, _data, _repo) = node().await;
    global_state(&server).await;
    let taken: Value = server
        .put("/_snapshot/backups/s1?wait_for_completion=true")
        .await
        .json();
    assert_eq!(taken["snapshot"]["include_global_state"], true, "{taken}");
    change_global_state(&server).await;

    // Without `include_global_state` the restore leaves the global state alone.
    server
        .post("/_snapshot/backups/s1/_restore?wait_for_completion=true")
        .await
        .assert_status_ok();
    server
        .get("/_ingest/pipeline/tag")
        .expect_failure()
        .await
        .assert_status_not_found();

    server
        .post("/_snapshot/backups/s1/_restore?wait_for_completion=true")
        .json(&json!({"include_global_state": true}))
        .await
        .assert_status_ok();
    for path in [
        "/_index_template/logs",
        "/_component_template/base",
        "/_ingest/pipeline/tag",
        "/_synonyms/shop",
        "/_scripts/all",
    ] {
        server.get(path).await.assert_status_ok();
    }
    assert_eq!(max_buckets(&server).await, "1234");
}

#[tokio::test]
async fn a_snapshot_without_the_global_state_restores_none() {
    let (server, _data, _repo) = node().await;
    global_state(&server).await;
    let taken: Value = server
        .put("/_snapshot/backups/s1?wait_for_completion=true")
        .json(&json!({"include_global_state": false}))
        .await
        .json();
    assert_eq!(taken["snapshot"]["include_global_state"], false, "{taken}");
    change_global_state(&server).await;

    server
        .post("/_snapshot/backups/s1/_restore?wait_for_completion=true")
        .json(&json!({"include_global_state": true}))
        .await
        .assert_status_ok();
    server
        .get("/_index_template/logs")
        .expect_failure()
        .await
        .assert_status_not_found();
    assert_eq!(max_buckets(&server).await, "99");
}
