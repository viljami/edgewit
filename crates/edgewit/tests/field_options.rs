//! `ignore_above`, `index: false` and `doc_values: false` (ADR 0112) on an index from a release that did not follow them.

use std::{fs, path::Path, sync::Arc};

use axum::http::StatusCode;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};

fn open(data: &Path) -> TestServer {
    let engine = Engine::new(Arc::new(Catalog::open(data).unwrap()), data, 15 << 20);
    engine.recover().unwrap();
    TestServer::new(edgewit::app(Arc::new(engine)))
}

/// Creates the index `old` with the fields `properties` as an older release left it: its catalog entry does not say
/// `flag`.
async fn from_an_older_release(data: &Path, properties: Value, flag: &str) -> TestServer {
    let server = open(data);
    let mappings = json!({ "properties": properties });
    server
        .put("/old")
        .json(&json!({ "mappings": mappings }))
        .await
        .assert_status_ok();
    drop(server);
    let path = data.join("catalog.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mappings = catalog["indices"][0]["mappings"].as_object_mut().unwrap();
    assert!(mappings.remove(flag).is_some());
    fs::write(&path, catalog.to_string()).unwrap();
    open(data)
}

async fn total(server: &TestServer, index: &str, query: Value) -> (StatusCode, Value) {
    let answer = server
        .post(&format!("/{index}/_count"))
        .json(&json!({ "query": query }))
        .await;
    let count = answer.json::<Value>()["count"].clone();
    (answer.status_code(), count)
}

#[tokio::test]
async fn an_old_index_keeps_every_value_searchable_until_it_is_reindexed() {
    let data = tempfile::tempdir().unwrap();
    let properties = json!({
        "k": {"type": "keyword", "ignore_above": 3},
        "n": {"type": "long", "index": false, "doc_values": false},
    });
    let server = from_an_older_release(data.path(), properties, "follows_options").await;
    server
        .put("/old/_doc/1?refresh=true")
        .json(&json!({"k": "abcdef", "n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
    let long = json!({"term": {"k": "abcdef"}});
    let number = json!({"term": {"n": 1}});

    assert_eq!(
        total(&server, "old", long.clone()).await,
        (StatusCode::OK, json!(1))
    );
    assert_eq!(
        total(&server, "old", number.clone()).await,
        (StatusCode::OK, json!(1))
    );
    // It also still takes a parameter that changes nothing in it.
    let update = json!({"properties": {"n": {"type": "long", "doc_values": false}}});
    server
        .put("/old/_mapping")
        .json(&update)
        .await
        .assert_status_ok();

    let mappings = server.get("/old/_mapping").await.json::<Value>()["old"].clone();
    server.put("/new").json(&mappings).await.assert_status_ok();
    let request = json!({"source": {"index": "old"}, "dest": {"index": "new"}});
    server
        .post("/_reindex?refresh=true")
        .json(&request)
        .await
        .assert_status_ok();
    assert_eq!(
        total(&server, "new", long).await,
        (StatusCode::OK, json!(0))
    );
    let (status, _) = total(&server, "new", number).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn retention_reads_a_timestamp_that_cannot_be_searched() {
    let data = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    ));
    engine.recover().unwrap();
    let server = TestServer::new(edgewit::app(engine.clone()));
    let timestamp = json!({"type": "date", "index": false, "doc_values": false});
    let body = json!({
        "settings": {"index.data.retention": 1},
        "mappings": {"properties": {"@timestamp": timestamp}},
    });
    server.put("/logs").json(&body).await.assert_status_ok();
    for (id, at) in [("old", "2020-01-01"), ("new", "2999-01-01")] {
        server
            .put(&format!("/logs/_doc/{id}?refresh=true"))
            .json(&json!({ "@timestamp": at }))
            .await
            .assert_status(StatusCode::CREATED);
    }

    let expired = engine.expire(1_790_000_000_000);
    assert_eq!(expired, [("logs".to_owned(), 1)]);

    server
        .get("/logs/_doc/old")
        .await
        .assert_status(StatusCode::NOT_FOUND);
    server.get("/logs/_doc/new").await.assert_status_ok();
}

#[tokio::test]
async fn an_old_index_finds_the_keywords_without_an_index_that_it_kept_as_terms() {
    let data = tempfile::tempdir().unwrap();
    let properties = json!({"k": {"type": "keyword", "index": false}});
    let server = from_an_older_release(data.path(), properties, "unindexed").await;
    for (id, value) in [("1", "alpha"), ("2", "beta")] {
        server
            .put(&format!("/old/_doc/{id}?refresh=true"))
            .json(&json!({ "k": value }))
            .await
            .assert_status(StatusCode::CREATED);
    }
    for query in [
        json!({"term": {"k": "alpha"}}),
        json!({"terms": {"k": ["alpha", "gamma"]}}),
        json!({"prefix": {"k": "al"}}),
        json!({"fuzzy": {"k": "alphe"}}),
        json!({"range": {"k": {"lt": "b"}}}),
    ] {
        let found = total(&server, "old", query.clone()).await;
        assert_eq!(found, (StatusCode::OK, json!(1)), "{query}");
    }
}

/// Until 34.0 every type took `ignore_above`, which changed nothing on most.
#[tokio::test]
async fn an_old_index_keeps_a_limit_that_a_new_one_may_not_have() {
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    let mapping = json!({"mappings": {"properties": {"n": {"type": "long", "index": true}}}});
    server.put("/old").json(&mapping).await.assert_status_ok();
    drop(server);
    let path = data.path().join("catalog.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    catalog["indices"][0]["mappings"]["options"]["n"]["ignore_above"] = json!(5);
    fs::write(&path, catalog.to_string()).unwrap();

    let server = open(data.path());
    server
        .put("/old/_doc/1?refresh=true")
        .json(&json!({"n": 1_234_567}))
        .await
        .assert_status(StatusCode::CREATED);
    let number = json!({"term": {"n": 1_234_567}});
    assert_eq!(
        total(&server, "old", number).await,
        (StatusCode::OK, json!(1))
    );
    let shown = server.get("/old/_mapping").await.json::<Value>()["old"].clone();
    assert_eq!(
        shown["mappings"]["properties"]["n"]["ignore_above"],
        json!(5)
    );
    server
        .put("/new")
        .json(&shown)
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}
