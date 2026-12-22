//! Snapshots of data streams on a single node (ADR 0130).

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A recovered single node whose `path.repo` is a temp dir.
fn node() -> (TestServer, TempDir, TempDir) {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    (TestServer::new(edgewit::app(Arc::new(engine))), data, repo)
}

/// Restores the snapshot `name` with `body`, and returns the restored indices and the streams the node then has.
async fn restored(server: &TestServer, name: &str, body: Value) -> (Value, Vec<String>) {
    let path = format!("/_snapshot/backups/{name}/_restore?wait_for_completion=true");
    let answer: Value = server.post(&path).json(&body).await.json();
    let streams: Value = server.get("/_data_stream").await.json();
    let names = streams["data_streams"].as_array().unwrap().iter();
    let names = names.map(|stream| stream["name"].as_str().unwrap().to_owned());
    (answer["snapshot"]["indices"].clone(), names.collect())
}

/// Names and answers as OpenSearch 3.10.1 gave them.
#[tokio::test]
async fn a_data_stream_restores_as_a_stream_when_it_is_named() {
    let (server, _data, _repo) = node();
    for (path, body) in [
        (
            "/_index_template/web",
            json!({"index_patterns": ["web-*"], "data_stream": {}}),
        ),
        ("/web-a/_create/1?refresh=true", json!({"@timestamp": 1})),
        (
            "/_snapshot/backups",
            json!({"type": "fs", "settings": {"location": "nightly"}}),
        ),
    ] {
        server.put(path).json(&body).await.assert_status_success();
    }
    for (name, indices, streams) in [
        ("whole", "web-*", json!(["web-a"])),
        ("indices", ".ds-web-*", json!([])),
    ] {
        let taken: Value = server
            .put(&format!(
                "/_snapshot/backups/{name}?wait_for_completion=true"
            ))
            .json(&json!({"indices": indices}))
            .await
            .json();
        assert_eq!(taken["snapshot"]["indices"], json!([".ds-web-a-000001"]));
        assert_eq!(taken["snapshot"]["data_streams"], streams, "{taken}");
    }

    let renamed =
        json!({"indices": "web-a", "rename_pattern": "^web-", "rename_replacement": "old-"});
    let (indices, streams) = restored(&server, "whole", renamed).await;
    assert_eq!(indices, json!([".ds-old-a-000001"]));
    assert_eq!(streams, ["old-a", "web-a"]);

    server.delete("/_data_stream/*").await.assert_status_ok();
    let (indices, streams) = restored(&server, "indices", json!({})).await;
    assert_eq!(indices, json!([".ds-web-a-000001"]));
    assert!(streams.is_empty(), "{streams:?}");

    server.delete("/.ds-web-a-000001").await.assert_status_ok();
    let (_, streams) = restored(&server, "whole", json!({})).await;
    assert_eq!(streams, ["web-a"]);
    let count: Value = server.get("/web-a/_count").await.json();
    assert_eq!(count["count"], 1);
}
