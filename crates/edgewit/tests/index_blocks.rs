//! `index.blocks.metadata`, over the whole API of a single node: metadata is neither read nor changed. The answers are
//! OpenSearch 3.10.1's. They are not compat tests because, while one index has the block, every request that lists all
//! indices is refused, those of other tests included. The other blocks are in
//! `crates/edgewit-e2e/tests/compat/index_blocks.rs`.

mod common;

use std::sync::Arc;

use axum::http::Method;
use axum_test::TestServer;
use common::{AppServer, server};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};

/// Sends the request and answers its status and its error's reason; an empty one without an error.
async fn send(server: &TestServer, method: &str, path: &str, body: &Value) -> (u16, String) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = server.method(method, path);
    if !body.is_null() {
        request = request.json(body);
    }
    let response = request.await;
    let answer = serde_json::from_slice::<Value>(response.as_bytes()).unwrap_or_default();
    let reason = answer["error"]["reason"].as_str().unwrap_or_default();
    (response.status_code().as_u16(), reason.to_owned())
}

/// `server` with `logs`, its alias `al` and document `1`, and `other`; `logs` has the block.
async fn block(server: &TestServer) {
    let logs = json!({
        "mappings": {"properties": {"n": {"type": "integer"}}},
        "aliases": {"al": {}},
    });
    let blocks = json!({"index.blocks.metadata": true});
    for (path, body) in [
        ("/logs", logs),
        ("/other", json!({})),
        ("/logs/_doc/1?refresh=true", json!({"n": 1})),
        ("/logs/_settings", blocks),
    ] {
        let (status, reason) = send(server, "PUT", path, &body).await;
        assert!(status < 300, "{path}: {reason}");
    }
}

#[rstest]
#[case::index("GET", "/logs", Value::Null)]
#[case::index_exists("HEAD", "/logs", Value::Null)]
#[case::by_pattern("GET", "/*", Value::Null)]
#[case::mapping("GET", "/al/_mapping", Value::Null)]
#[case::every_mapping("GET", "/_mapping", Value::Null)]
#[case::settings("GET", "/logs/_settings", Value::Null)]
#[case::aliases_of_an_index("GET", "/logs/_alias", Value::Null)]
#[case::alias("GET", "/_alias/al", Value::Null)]
#[case::alias_exists("HEAD", "/_alias/al", Value::Null)]
#[case::stats("GET", "/logs/_stats", Value::Null)]
#[case::every_stat("GET", "/_stats", Value::Null)]
#[case::cat_indices("GET", "/_cat/indices", Value::Null)]
#[case::cat_index("GET", "/_cat/indices/logs", Value::Null)]
#[case::cat_aliases("GET", "/_cat/aliases/al", Value::Null)]
#[case::cat_shards("GET", "/_cat/shards/logs", Value::Null)]
#[case::cat_segments("GET", "/_cat/segments/logs", Value::Null)]
#[case::recovery("GET", "/logs/_recovery", Value::Null)]
#[case::clear_cache("POST", "/logs/_cache/clear", Value::Null)]
#[case::put_mapping("PUT", "/logs/_mapping", json!({"properties": {"q": {"type": "keyword"}}}))]
#[case::put_settings("PUT", "/logs/_settings", json!({"index.blocks.write": true}))]
#[case::put_two_settings(
    "PUT",
    "/logs/_settings",
    json!({"index.blocks.metadata": null, "index.blocks.read_only": null}),
)]
#[case::put_alias("PUT", "/logs/_alias/new", Value::Null)]
#[case::new_field("PUT", "/logs/_doc/2", json!({"q": 1}))]
#[case::updated_field("POST", "/logs/_update/1", json!({"doc": {"q": 1}}))]
#[case::force_merge("POST", "/logs/_forcemerge", Value::Null)]
#[case::close("POST", "/logs/_close", Value::Null)]
#[case::open("POST", "/logs/_open", Value::Null)]
#[case::add_block("PUT", "/logs/_block/write", Value::Null)]
#[case::delete("DELETE", "/logs", Value::Null)]
#[case::delete_by_pattern("DELETE", "/*", Value::Null)]
#[tokio::test]
async fn metadata_is_neither_read_nor_changed(
    server: AppServer,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
) {
    block(&server).await;
    let (status, reason) = send(&server, method, path, &body).await;
    assert_eq!(status, 403, "{reason}");
    if method != "HEAD" {
        let block = "[FORBIDDEN/9/index metadata (api)]";
        assert_eq!(reason, format!("index [logs] blocked by: {block};"));
    }
}

#[rstest]
#[case::write("PUT", "/logs/_doc/1", json!({"n": 2}))]
#[case::delete_document("DELETE", "/logs/_doc/1", Value::Null)]
#[case::get("GET", "/logs/_doc/1", Value::Null)]
#[case::search("GET", "/logs/_search", Value::Null)]
#[case::refresh("POST", "/logs/_refresh", Value::Null)]
#[case::field_caps("GET", "/logs/_field_caps?fields=*", Value::Null)]
#[case::health("GET", "/_cluster/health/logs", Value::Null)]
#[case::resolve("GET", "/_resolve/index/logs", Value::Null)]
#[case::state("GET", "/_cluster/state/metadata/logs", Value::Null)]
#[case::cat_count("GET", "/_cat/count/logs", Value::Null)]
#[case::another_index("GET", "/_cat/indices/other", Value::Null)]
#[case::node_stats("GET", "/_nodes/stats", Value::Null)]
#[case::lifted("PUT", "/logs/_settings", json!({"index.blocks.metadata": false}))]
#[case::read_only_on_top("PUT", "/logs/_settings", json!({"index.blocks.read_only": true}))]
#[tokio::test]
async fn documents_and_other_indices_go_on(
    server: AppServer,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
) {
    block(&server).await;
    let (status, reason) = send(&server, method, path, &body).await;
    assert_eq!((status, reason.as_str()), (200, ""));
}

/// OpenSearch lists the blocks of every blocked index of a request.
#[rstest]
#[tokio::test]
async fn every_blocked_index_is_named(server: AppServer) {
    block(&server).await;
    for (index, blocks) in [("logs", "read_only"), ("other", "read_only")] {
        let body = json!({format!("index.blocks.{blocks}"): true});
        send(&server, "PUT", &format!("/{index}/_settings"), &body).await;
    }
    let (_, reason) = send(&server, "DELETE", "/*", &Value::Null).await;
    assert_eq!(
        reason,
        "index [logs] blocked by: [FORBIDDEN/9/index metadata (api), FORBIDDEN/5/index read-only (api)];\
         index [other] blocked by: [FORBIDDEN/5/index read-only (api)];"
    );
}

/// The API adds the block, and the only change that passes afterwards lifts it.
#[rstest]
#[tokio::test]
async fn the_block_api_adds_the_block(server: AppServer) {
    server.put("/logs").await.assert_status_ok();
    let added: Value = server.put("/logs/_block/metadata").await.json();
    assert_eq!(added["indices"], json!([{"name": "logs", "blocked": true}]));
    assert_eq!(send(&server, "GET", "/logs", &Value::Null).await.0, 403);
    let lift = json!({"index.blocks.metadata": null});
    assert_eq!(send(&server, "PUT", "/logs/_settings", &lift).await.0, 200);
    assert_eq!(send(&server, "GET", "/logs", &Value::Null).await.0, 200);
}

/// A restored index has its documents and the blocks it had, or those the request gives it.
#[tokio::test]
async fn a_restore_brings_the_documents_and_the_blocks_back() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    let created = json!({"settings": {"index.blocks.write": null}});
    let repository = json!({"type": "fs", "settings": {"location": "nightly"}});
    let restored = json!({
        "rename_pattern": "logs",
        "rename_replacement": "copy",
        "index_settings": {"index.blocks.metadata": true},
    });
    let wait = "wait_for_completion=true";
    for (method, path, body) in [
        ("PUT", "/logs", created),
        ("PUT", "/logs/_doc/1?refresh=true", json!({"n": 1})),
        ("PUT", "/logs/_block/write", Value::Null),
        ("PUT", "/_snapshot/nightly", repository),
        ("PUT", &format!("/_snapshot/nightly/s?{wait}"), Value::Null),
        (
            "POST",
            &format!("/_snapshot/nightly/s/_restore?{wait}"),
            restored,
        ),
    ] {
        let (status, reason) = send(&server, method, path, &body).await;
        assert!(status < 300, "{path}: {status} {reason}");
    }
    let count: Value = server.get("/copy/_count").await.json();
    assert_eq!(count["count"], 1, "{count}");
    let (_, write) = send(&server, "PUT", "/copy/_doc/2", &json!({"n": 2})).await;
    let (_, read) = send(&server, "GET", "/copy", &Value::Null).await;
    assert_eq!(
        write,
        "index [copy] blocked by: [FORBIDDEN/8/index write (api)];"
    );
    assert_eq!(
        read,
        "index [copy] blocked by: [FORBIDDEN/9/index metadata (api)];"
    );
}
