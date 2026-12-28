//! Indices searched from a snapshot on a single node (ADR 0143). OpenSearch 3.10.1 with a `warm` role gives the same
//! answers; the compatibility tests cannot ask for them, since the OpenSearch they run against has no such role.

use std::{path::Path, sync::Arc};

use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

const BLOCKED: &str = "index [cold] blocked by: [FORBIDDEN/13/remote index is read-only];";

/// A node over `dir` with the `warm` role beside the others.
fn start(dir: &Path) -> TestServer {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![dir.join("repo")]);
    let node = Node {
        roles: ["cluster_manager", "data", "warm"]
            .map(str::to_owned)
            .to_vec(),
        ..Node::default()
    };
    TestServer::new(edgewit::app_with(Arc::new(engine), Arc::new(node)))
}

/// Such a node, whose snapshot `r/s` holds `logs` of three documents in two shards.
async fn node() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path());
    let logs = json!({"settings": {
        "number_of_shards": 2, "refresh_interval": "7s", "replication.type": "SEGMENT",
    }, "aliases": {"all": {}}});
    server.put("/logs").json(&logs).await.assert_status_ok();
    for id in [1, 2, 3, 3] {
        let path = format!("/logs/_doc/{id}");
        server.put(&path).json(&json!({"n": id})).await;
    }
    let repository = json!({"type": "fs", "settings": {"location": "r"}});
    let put = server.put("/_snapshot/r").json(&repository).await;
    put.assert_status_ok();
    let take = "/_snapshot/r/s?wait_for_completion=true";
    server.put(take).await.assert_status_ok();
    (server, dir)
}

/// Restores `logs` as `cold`, searched from the snapshot, with `more` in the request.
async fn restore(server: &TestServer, more: Value) -> Value {
    let mut body = json!({
        "storage_type": "remote_snapshot", "rename_pattern": "logs", "rename_replacement": "cold",
    });
    for (key, value) in more.as_object().unwrap() {
        body[key] = value.clone();
    }
    let path = "/_snapshot/r/s/_restore?wait_for_completion=true";
    server.post(path).json(&body).await.json()
}

#[tokio::test]
async fn it_reads_as_the_index_did() {
    let (server, dir) = node().await;
    let restored = restore(
        &server,
        json!({"index_settings": {"number_of_replicas": 0}}),
    )
    .await;
    assert_eq!(
        restored["snapshot"]["shards"],
        json!({"total": 2, "failed": 0, "successful": 2}),
        "{restored}"
    );
    server.delete("/logs").await.assert_status_ok();
    let found: Value = server.get("/all/_search?q=n:3").await.json();
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
    let read: Value = server.get("/cold/_doc/3").await.json();
    assert_eq!(
        (&read["_version"], &read["_source"]),
        (&json!(2), &json!({"n": 3}))
    );

    let shown: Value = server.get("/cold/_settings").await.json();
    let shown = &shown["cold"]["settings"]["index"];
    assert_eq!(shown["store"], json!({"type": "remote_snapshot"}));
    assert_eq!(shown["replication"], json!({"type": "DOCUMENT"}));
    let of = &shown["searchable_snapshot"];
    assert_eq!(
        (&of["repository"], &of["snapshot_id"]["name"]),
        (&json!("r"), &json!("s"))
    );
    assert_eq!(
        (&shown["refresh_interval"], &shown["number_of_replicas"]),
        (&json!("7s"), &json!("0"))
    );

    // After a restart too, and without a copy on the node.
    drop(server);
    let server = start(dir.path());
    let count: Value = server.get("/cold/_count").await.json();
    assert_eq!(count["count"], 3, "{count}");
    let indices = std::fs::read_dir(dir.path().join("indices")).unwrap();
    for index in indices {
        assert!(!index.unwrap().path().join("tantivy").exists());
    }
    let stats: Value = server.get("/_nodes/stats/file_cache").await.json();
    let nodes = stats["nodes"].as_object().unwrap();
    let cache = &nodes.values().next().unwrap()["aggregate_file_cache"];
    let used = cache["used_in_bytes"].as_u64();
    assert!(used > Some(0), "{stats}");

    let pruned: Value = server.post("/_filecache/prune?nodes=_local").await.json();
    assert_eq!(pruned["total_pruned_bytes"].as_u64(), used, "{pruned}");
    let node = pruned["nodes"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(node["pruned_bytes"].as_u64(), used);
    assert_eq!(node["cache_capacity"], cache["total_in_bytes"]);
    let again: Value = server.post("/_filecache/prune").await.json();
    assert_eq!(again["total_pruned_bytes"], 0);
    let search: Value = server.get("/cold/_search?q=n:3").await.json();
    assert_eq!(search["hits"]["total"]["value"], 1, "{search}");
}

#[tokio::test]
async fn it_takes_no_change_but_its_placement_and_its_deletion() {
    let (server, _dir) = node().await;
    restore(&server, json!({})).await;
    let error = |answer: &Value| answer["error"]["reason"].clone();
    let put = server.put("/cold/_doc/1").json(&json!({"n": 9})).await;
    assert_eq!(
        (put.status_code().as_u16(), error(&put.json())),
        (403, json!(BLOCKED))
    );
    let bulk = "{\"delete\":{\"_id\":\"1\"}}\n{\"index\":{}}\n{}\n";
    let bulk = server
        .post("/cold/_bulk")
        .text(bulk)
        .content_type("application/x-ndjson")
        .await;
    let bulk: Value = bulk.json();
    for item in bulk["items"].as_array().unwrap() {
        let item = item.as_object().unwrap().values().next().unwrap();
        assert_eq!(
            (&item["status"], error(item)),
            (&json!(403), json!(BLOCKED))
        );
    }
    for path in ["_forcemerge", "_close", "_open"] {
        let refused = server.post(&format!("/cold/{path}")).await;
        assert_eq!(error(&refused.json()), BLOCKED, "{path}");
    }
    assert_eq!(
        error(&server.put("/cold/_block/write").await.json()),
        BLOCKED
    );
    let mapping = json!({"properties": {"x": {"type": "keyword"}}});
    let refused = server.put("/cold/_mapping").json(&mapping).await;
    assert_eq!(error(&refused.json()), BLOCKED);
    for path in ["_refresh", "_flush", "_cache/clear"] {
        server
            .post(&format!("/cold/{path}"))
            .await
            .assert_status_ok();
    }
    let blocks: Value = server.get("/_cluster/state/blocks").await.json();
    assert_eq!(
        blocks["blocks"]["indices"]["cold"],
        json!({"13": {
            "description": "remote index is read-only", "retryable": false,
            "levels": ["metadata_write", "write"],
        }})
    );
    let alias = json!({"actions": [{"add": {"index": "cold", "alias": "a"}}]});
    server
        .post("/_aliases")
        .json(&alias)
        .await
        .assert_status_ok();
    server.delete("/cold/_alias/a").await.assert_status_ok();
    server.delete("/cold").await.assert_status_ok();
}

#[rstest]
#[case::replicas(json!({"index.number_of_replicas": 2}), 200)]
#[case::allocation(json!({"index.routing.allocation.include.zone": "a"}), 200)]
#[case::refresh(json!({"index.refresh_interval": "1s"}), 403)]
#[case::both(json!({"index.number_of_replicas": 2, "index.refresh_interval": "1s"}), 403)]
#[case::read_only(json!({"index.blocks.read_only": true}), 200)]
#[case::write(json!({"index.blocks.write": true}), 403)]
#[tokio::test]
async fn it_takes_some_settings(#[case] settings: Value, #[case] status: u16) {
    let (server, _dir) = node().await;
    restore(&server, json!({})).await;
    let answer = server.put("/cold/_settings").json(&settings).await;
    assert_eq!(answer.status_code().as_u16(), status, "{}", answer.text());
}

#[tokio::test]
async fn its_snapshot_stays_while_it_is_there() {
    let (server, dir) = node().await;
    restore(&server, json!({})).await;
    let kept = server.delete("/_snapshot/r/s").await;
    assert_eq!(kept.status_code(), 409);
    assert_eq!(
        kept.json::<Value>()["error"]["type"],
        "snapshot_in_use_deletion_exception"
    );
    // Another restore reads the same segments.
    let segments = dir.path().join("repo/r/_searchable");
    let made = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
    let before = made(&segments);
    let again = restore(&server, json!({"rename_replacement": "colder"})).await;
    assert_eq!(again["snapshot"]["indices"], json!(["colder"]), "{again}");
    assert_eq!(made(&segments), before);
    server.delete("/cold,colder").await.assert_status_ok();
    server.delete("/_snapshot/r/s").await.assert_status_ok();
    assert_eq!(std::fs::read_dir(segments).map_or(0, Iterator::count), 0);
}

#[tokio::test]
async fn a_copy_of_it_is_an_ordinary_snapshot() {
    let (server, _dir) = node().await;
    restore(&server, json!({})).await;
    let take = server
        .put("/_snapshot/r/t?wait_for_completion=true")
        .json(&json!({"indices": "cold"}))
        .await;
    take.assert_status_ok();
    let back = json!({"rename_pattern": "cold", "rename_replacement": "warm"});
    let path = "/_snapshot/r/t/_restore?wait_for_completion=true";
    server.post(path).json(&back).await.assert_status_ok();
    let written = server.put("/warm/_doc/4").json(&json!({"n": 4})).await;
    assert_eq!(written.status_code(), 201, "{}", written.text());
    let count: Value = server.get("/warm/_count").await.json();
    assert_eq!(count["count"], 3, "{count}");
}

#[tokio::test]
async fn it_shows_as_recovered_from_its_snapshot() {
    let (server, _dir) = node().await;
    restore(&server, json!({})).await;
    let recovery: Value = server.get("/cold/_recovery").await.json();
    let shard = &recovery["cold"]["shards"][0];
    assert_eq!(shard["type"], "SNAPSHOT");
    assert_eq!(
        shard["source"],
        json!({"repository": "r", "snapshot": "s", "index": "logs", "isSearchableSnapshot": true})
    );
    let path =
        "/_cat/recovery/cold?h=type,stage,repository,snapshot,files,files_percent&format=json";
    let rows: Value = server.get(path).await.json();
    assert_eq!(
        rows[0],
        json!({
            "type": "snapshot", "stage": "done", "repository": "r", "snapshot": "s", "files": "0",
            "files_percent": "100.0%",
        })
    );
}
