//! Limits on mappings (ADR 0109) where OpenSearch has nothing to compare: requests that used to
//! hurt a node, and indices from a release without the limits.

mod common;

use std::{fs, path::Path, sync::Arc};

use axum::http::StatusCode;
use axum_test::TestServer;
use common::server;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Map, Value, json};

fn open(data: &Path, repo: &Path) -> TestServer {
    let engine = Engine::new(Arc::new(Catalog::open(data).unwrap()), data, 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.to_owned()]);
    TestServer::new(edgewit::app(Arc::new(engine)))
}

/// A value in `objects` objects named `o`.
fn deep(objects: usize) -> Value {
    (0..objects).fold(json!("v"), |inner, _| json!({"o": inner}))
}

#[tokio::test]
async fn one_document_cannot_blow_up_the_mappings() {
    let server = server();
    let wide: Map<String, Value> = (0..5000).map(|n| (format!("f{n}"), json!(n))).collect();
    let tall = deep(60);

    for document in [Value::Object(wide), tall] {
        server.put("/logs").await.assert_status_ok();
        let refused = server.put("/logs/_doc/1").json(&document).await;
        refused.assert_status(StatusCode::BAD_REQUEST);
        let mappings = server.get("/logs/_mapping").await.json::<Value>();
        assert_eq!(mappings, json!({"logs": {"mappings": {}}}));
        server.delete("/logs").await.assert_status_ok();
    }
}

/// A data directory as a release without the limits left it: `old` has 1,485 fields, 25 levels and 60 `nested` fields,
/// and its catalog knows nothing of limits.
async fn before_the_limits(data: &Path, repo: &Path) {
    let mut properties: Map<String, Value> = (0..1400)
        .map(|n| (format!("f{n}"), json!({"type": "keyword"})))
        .collect();
    for n in 0..60 {
        properties.insert(format!("n{n}"), json!({"type": "nested"}));
    }
    let leaf = json!({"o": {"type": "keyword"}});
    let levels = (0..24).fold(leaf, |inner, _| json!({"o": {"properties": inner}}));
    properties.extend(levels.as_object().unwrap().clone());
    let raised = json!({
        "index.mapping.total_fields.limit": 5000,
        "index.mapping.depth.limit": 100,
        "index.mapping.nested_fields.limit": 100,
    });
    let server = open(data, repo);
    server
        .put("/old")
        .json(&json!({"settings": raised, "mappings": {"properties": properties}}))
        .await
        .assert_status_ok();
    server
        .put("/old/_doc/before?refresh=true")
        .json(&json!({"f1399": "x"}))
        .await
        .assert_status(StatusCode::CREATED);
    drop(server);

    let path = data.join("catalog.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let settings = catalog["indices"][0]["settings"].as_object_mut().unwrap();
    settings.retain(|name, _| !name.starts_with("mapping_"));
    fs::write(&path, catalog.to_string()).unwrap();
}

async fn hits(server: &TestServer, index: &str, field: &str) -> Value {
    let query = json!({"query": {"exists": {"field": field}}});
    let path = format!("/{index}/_search?filter_path=hits.total.value");
    let answer = server.post(&path).json(&query).await;
    answer.assert_status_ok();
    answer.json::<Value>()["hits"]["total"]["value"].clone()
}

#[tokio::test]
async fn an_index_over_the_limits_opens_searches_and_takes_documents_without_new_fields() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    before_the_limits(data.path(), repo.path()).await;
    let server = open(data.path(), repo.path());

    assert_eq!(hits(&server, "old", "f1399").await, 1);
    let deepest = deep(25);
    for (id, document) in [("1", json!({"f0": "x", "n59": [{}]})), ("2", deepest)] {
        let written = server
            .put(&format!("/old/_doc/{id}?refresh=true"))
            .json(&document)
            .await;
        assert_eq!(written.status_code(), StatusCode::CREATED, "{written:?}");
    }
    assert_eq!(hits(&server, "old", "f0").await, 1);
    let new_field = server.put("/old/_doc/3").json(&json!({"new": 1})).await;
    new_field.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        new_field.json::<Value>()["error"]["reason"],
        "Limit of total fields [1000] has been exceeded"
    );
    // With its limits raised it grows again.
    let raised = json!({
        "index.mapping.total_fields.limit": 2000,
        "index.mapping.depth.limit": 30,
        "index.mapping.nested_fields.limit": 60,
    });
    server
        .put("/old/_settings")
        .json(&raised)
        .await
        .assert_status_ok();
    server
        .put("/old/_doc/3")
        .json(&json!({"new": 1}))
        .await
        .assert_status(StatusCode::CREATED);
}

#[tokio::test]
async fn an_index_over_the_limits_is_restored_with_limits_that_fit_it() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    before_the_limits(data.path(), repo.path()).await;
    let server = open(data.path(), repo.path());
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .assert_status_ok();

    server
        .post("/_snapshot/backups/first/_restore?wait_for_completion=true")
        .json(&json!({"indices": "old", "rename_pattern": "old", "rename_replacement": "copy"}))
        .await
        .assert_status_ok();

    assert_eq!(hits(&server, "copy", "f1399").await, 1);
    let settings = server.get("/copy/_settings").await.json::<Value>();
    assert_eq!(
        settings["copy"]["settings"]["index"]["mapping"],
        json!({
            "total_fields": {"limit": "1485"}, "depth": {"limit": "25"}, "nested_fields": {"limit": "60"},
        })
    );
}
