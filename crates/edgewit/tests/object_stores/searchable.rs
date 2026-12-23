//! Indices searched from a snapshot in an object store (ADR 0143): the node reads their segments from the store.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_objectstore::Remote;
use serde_json::{Value, json};

/// Takes a snapshot in the repository `cloud`, defined as `repository`, and searches it there. `stored` lists the names
/// the fake holds.
pub async fn round_trip(remote: Remote, repository: &Value, stored: impl Fn() -> Vec<String>) {
    let data = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    engine.repositories().set_remote(Arc::new(remote));
    let node = Node {
        roles: ["cluster_manager", "data", "warm"]
            .map(str::to_owned)
            .to_vec(),
        ..Node::default()
    };
    let server = TestServer::new(edgewit::app_with(Arc::new(engine), Arc::new(node)));
    for id in 1..=3 {
        let path = format!("/logs/_doc/{id}?refresh=true");
        let written = server.put(&path).json(&json!({"n": id})).await;
        assert_eq!(written.status_code(), 201, "{}", written.text());
    }
    let cloud = server.put("/_snapshot/cloud").json(repository).await;
    cloud.assert_status_ok();
    let taken = "/_snapshot/cloud/first?wait_for_completion=true";
    server.put(taken).await.assert_status_ok();
    server.delete("/logs").await.assert_status_ok();

    let restored = server
        .post("/_snapshot/cloud/first/_restore?wait_for_completion=true")
        .json(&json!({"storage_type": "remote_snapshot"}))
        .await;
    restored.assert_status_ok();
    let sum =
        json!({"query": {"range": {"n": {"gte": 2}}}, "aggs": {"n": {"sum": {"field": "n"}}}});
    let found: Value = server.post("/logs/_search").json(&sum).await.json();
    assert_eq!(found["hits"]["total"]["value"], 2, "{found}");
    assert_eq!(found["aggregations"]["n"]["value"], 5.0, "{found}");

    let segments = || {
        let names = stored().into_iter();
        names.filter(|name| name.contains("/_searchable/")).count()
    };
    assert!(segments() > 0, "{:?}", stored());
    server.delete("/logs").await.assert_status_ok();
    server
        .delete("/_snapshot/cloud/first")
        .await
        .assert_status_ok();
    assert_eq!(segments(), 0, "{:?}", stored());
}
