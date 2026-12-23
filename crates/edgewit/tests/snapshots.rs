//! Snapshots on a single node (ADR 0025): an `fs` repository under `path.repo`, a snapshot of an index, and its
//! restore under the same or a new name.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine, snapshot::layout};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A recovered single node whose `path.repo` is a temp dir, with `logs` holding three documents.
async fn node() -> (TestServer, TempDir, TempDir) {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    server
        .put("/logs")
        .json(&json!({
            "settings": {"number_of_shards": 2},
            "mappings": {"properties": {"n": {"type": "long"}}},
            "aliases": {"current": {}},
        }))
        .await
        .assert_status_ok();
    let bulk = (1..=3)
        .map(|n| {
            format!(
                "{}\n{}\n",
                json!({"index": {"_id": n.to_string()}}),
                json!({"n": n})
            )
        })
        .collect::<Vec<_>>()
        .concat();
    server
        .post("/logs/_bulk?refresh=true")
        .text(bulk)
        .content_type("application/json")
        .await
        .assert_status_ok();
    (server, data, repo)
}

#[tokio::test]
async fn a_snapshot_restores_under_its_own_name_or_a_new_one() {
    let (server, _data, repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let taken: Value = server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .json();
    assert_eq!(taken["snapshot"]["indices"], json!(["logs"]), "{taken}");
    assert_eq!(
        taken["snapshot"]["shards"],
        json!({"total": 2, "failed": 0, "successful": 2})
    );
    assert!(repo.path().join("nightly/first/snapshot.json").is_file());

    let copy: Value = server
        .post("/_snapshot/backups/first/_restore?wait_for_completion=true")
        .json(&json!({"rename_pattern": "logs", "rename_replacement": "logs-copy", "include_aliases": false}))
        .await
        .json();
    assert_eq!(copy["snapshot"]["indices"], json!(["logs-copy"]), "{copy}");
    let count: Value = server.get("/logs-copy/_count").await.json();
    assert_eq!(count["count"], 3);
    let aliases: Value = server.get("/logs-copy/_alias").await.json();
    assert_eq!(aliases["logs-copy"]["aliases"], json!({}));

    server.delete("/logs").await.assert_status_ok();
    let accepted: Value = server
        .post("/_snapshot/backups/first/_restore")
        .await
        .json();
    assert_eq!(accepted, json!({"accepted": true}));
    let through_alias: Value = server.get("/current/_count").await.json();
    assert_eq!(through_alias["count"], 3);
    let doc: Value = server.get("/logs/_doc/2").await.json();
    assert_eq!(doc["_source"], json!({"n": 2}));
}

#[tokio::test]
async fn snapshots_refuse_what_opensearch_refuses() {
    let (server, _data, _repo) = node().await;
    let outside = server
        .put("/_snapshot/out")
        .json(&json!({"type": "fs", "settings": {"location": "/elsewhere"}}))
        .expect_failure()
        .await;
    assert_eq!(outside.status_code(), 500);
    assert_eq!(
        outside.json::<Value>()["error"]["type"],
        "repository_exception"
    );

    let missing = server.get("/_snapshot/nope").expect_failure().await;
    assert_eq!(missing.status_code(), 404);
    assert_eq!(missing.json::<Value>()["error"]["reason"], "[nope] missing");

    server
        .put("/_snapshot/r")
        .json(&json!({"type": "fs", "settings": {"location": "r"}}))
        .await
        .assert_status_ok();
    server.put("/_snapshot/r/s1").await.assert_status_ok();
    let again = server.put("/_snapshot/r/s1").expect_failure().await;
    assert_eq!(
        again.json::<Value>()["error"]["type"],
        "invalid_snapshot_name_exception"
    );
    let upper = server.put("/_snapshot/r/Upper").expect_failure().await;
    assert_eq!(
        upper.json::<Value>()["error"]["reason"],
        "[r:Upper] Invalid snapshot name [Upper], must be lowercase"
    );
    let gone = server.get("/_snapshot/r/s2").expect_failure().await;
    assert_eq!(
        gone.json::<Value>()["error"]["type"],
        "snapshot_missing_exception"
    );
    let not_in = server
        .post("/_snapshot/r/s1/_restore")
        .json(&json!({"indices": "other"}))
        .expect_failure()
        .await;
    assert_eq!(
        not_in.json::<Value>()["error"]["type"],
        "snapshot_restore_exception"
    );
    server.delete("/_snapshot/r/s1").await.assert_status_ok();
    server.delete("/_snapshot/r").await.assert_status_ok();
}

/// The number of document chunks in the repository at `location`.
fn chunks(location: &std::path::Path) -> usize {
    std::fs::read_dir(location.join("_blobs")).map_or(0, Iterator::count)
}

#[tokio::test]
async fn a_second_snapshot_of_unchanged_shards_writes_no_new_chunks() {
    let (server, _data, repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let location = repo.path().join("nightly");
    server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .assert_status_ok();
    let after_first = chunks(&location);
    assert!(after_first >= 1, "the documents are in chunks");
    server
        .put("/_snapshot/backups/second?wait_for_completion=true")
        .await
        .assert_status_ok();
    assert_eq!(chunks(&location), after_first);

    server
        .delete("/_snapshot/backups/first")
        .await
        .assert_status_ok();
    let restored: Value = server
        .post("/_snapshot/backups/second/_restore?wait_for_completion=true")
        .json(&json!({"rename_pattern": "logs", "rename_replacement": "logs-again"}))
        .await
        .json();
    assert_eq!(
        restored["snapshot"]["indices"],
        json!(["logs-again"]),
        "{restored}"
    );
    let count: Value = server.get("/logs-again/_count").await.json();
    assert_eq!(count["count"], 3);

    // Chunks written within the last hour are kept, since a snapshot being taken may list them.
    let cleaned: Value = server.post("/_snapshot/backups/_cleanup").await.json();
    assert_eq!(
        cleaned,
        json!({"results": {"deleted_bytes": 0, "deleted_blobs": 0}})
    );
    assert_eq!(chunks(&location), after_first);
}

#[tokio::test]
async fn cleaning_up_a_missing_repository_is_a_404() {
    let (server, _data, _repo) = node().await;
    let answer = server
        .post("/_snapshot/nowhere/_cleanup")
        .expect_failure()
        .await;
    answer.assert_status_not_found();
    let body: Value = answer.json();
    assert_eq!(
        body["error"]["type"], "repository_missing_exception",
        "{body}"
    );
}

/// `backups` at `nightly`, with the snapshot `first` of `logs`.
async fn with_first_snapshot(server: &TestServer) {
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    server
        .put("/_snapshot/backups/first?wait_for_completion=true")
        .await
        .assert_status_ok();
}

#[tokio::test]
async fn the_status_counts_each_shard_and_what_it_added() {
    let (server, _data, _repo) = node().await;
    with_first_snapshot(&server).await;
    server
        .put("/_snapshot/backups/second?wait_for_completion=true")
        .await
        .assert_status_ok();
    let body: Value = server
        .get("/_snapshot/backups/first,second/_status")
        .await
        .json();
    let [first, second] = [&body["snapshots"][0], &body["snapshots"][1]];
    assert_eq!(first["snapshot"], "first", "{body}");
    assert_eq!(first["repository"], "backups");
    assert_eq!(first["state"], "SUCCESS");
    assert_eq!(
        first["shards_stats"],
        json!({"initializing": 0, "started": 0, "finalizing": 0, "done": 2, "failed": 0, "total": 2})
    );
    let total = &first["stats"]["total"];
    assert!(total["file_count"].as_u64() >= Some(1), "{first}");
    assert_eq!(
        first["stats"]["incremental"], *total,
        "the first snapshot adds every chunk"
    );
    assert_eq!(first["indices"]["logs"]["shards"]["0"]["stage"], "DONE");
    assert_eq!(second["stats"]["total"], *total, "{second}");
    assert_eq!(
        second["stats"]["incremental"],
        json!({"file_count": 0, "size_in_bytes": 0}),
        "nothing changed in between"
    );

    for path in ["/_snapshot/_status", "/_snapshot/backups/_status"] {
        let running: Value = server.get(path).await.json();
        assert_eq!(running, json!({"snapshots": []}), "{path}");
    }
    server
        .get("/_snapshot/backups/missing/_status")
        .expect_failure()
        .await
        .assert_status_not_found();
}

#[tokio::test]
async fn a_clone_shares_the_snapshot_s_chunks_and_restores() {
    let (server, _data, repo) = node().await;
    with_first_snapshot(&server).await;
    let before = chunks(&repo.path().join("nightly"));
    let cloned: Value = server
        .put("/_snapshot/backups/first/_clone/copy")
        .json(&json!({"indices": "lo*"}))
        .await
        .json();
    assert_eq!(cloned, json!({"acknowledged": true}));
    assert_eq!(chunks(&repo.path().join("nightly")), before);
    let listed: Value = server.get("/_snapshot/backups/copy").await.json();
    assert_eq!(
        listed["snapshots"][0]["indices"],
        json!(["logs"]),
        "{listed}"
    );
    assert_eq!(listed["snapshots"][0]["shards"]["successful"], 2);

    server
        .delete("/_snapshot/backups/first")
        .await
        .assert_status_ok();
    server.delete("/logs").await.assert_status_ok();
    server
        .post("/_snapshot/backups/copy/_restore?wait_for_completion=true")
        .await
        .assert_status_ok();
    let count: Value = server.get("/logs/_count").await.json();
    assert_eq!(count["count"], 3);

    let taken = server
        .put("/_snapshot/backups/copy/_clone/copy")
        .json(&json!({"indices": "*"}))
        .expect_failure()
        .await;
    taken.assert_status_bad_request();
    let body: Value = taken.json();
    assert_eq!(
        body["error"]["type"], "invalid_snapshot_name_exception",
        "{body}"
    );
    server
        .put("/_snapshot/backups/copy/_clone/other")
        .json(&json!({}))
        .expect_failure()
        .await
        .assert_status_bad_request();
}

#[tokio::test]
async fn verifying_a_repository_names_the_node() {
    let (server, _data, repo) = node().await;
    with_first_snapshot(&server).await;
    let body: Value = server.post("/_snapshot/backups/_verify").await.json();
    let nodes = body["nodes"].as_object().unwrap();
    assert_eq!(nodes.len(), 1, "{body}");
    assert!(
        nodes.values().all(|node| node["name"].is_string()),
        "{body}"
    );
    let leftovers: Vec<_> = std::fs::read_dir(repo.path().join("nightly"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("tests-"))
        .collect();
    assert!(leftovers.is_empty(), "the check removes its file");
    server
        .post("/_snapshot/missing/_verify")
        .expect_failure()
        .await
        .assert_status_not_found();
}

#[tokio::test]
async fn a_snapshot_without_waiting_is_taken_in_the_background() {
    let (server, _data, _repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let accepted: Value = server.put("/_snapshot/backups/later").await.json();
    assert_eq!(accepted, json!({"accepted": true}));

    let mut listed = Value::Null;
    for _ in 0..200 {
        listed = server.get("/_snapshot/backups/later").await.json();
        if listed["snapshots"][0]["state"] == "SUCCESS" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(listed["snapshots"][0]["state"], "SUCCESS", "{listed}");
    assert_eq!(
        listed["snapshots"][0]["shards"],
        json!({"total": 2, "failed": 0, "successful": 2})
    );

    let taken = server
        .put("/_snapshot/backups/later")
        .expect_failure()
        .await;
    assert_eq!(taken.status_code(), 400);
    assert_eq!(
        taken.json::<Value>()["error"]["type"],
        "invalid_snapshot_name_exception"
    );
}

#[tokio::test]
async fn a_running_snapshot_is_listed_and_cannot_be_restored_or_cloned() {
    let (server, _data, repo) = node().await;
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    // A snapshot whose description is written but whose shards are not yet.
    let running = layout::Info {
        snapshot: "running".to_owned(),
        uuid: "test-uuid".to_owned(),
        indices: [(
            "logs".to_owned(),
            layout::Index {
                data_stream: None,
                body: json!({}),
                shards: 2,
            },
        )]
        .into(),
        include_global_state: true,
        metadata: None,
        start_time_in_millis: 1,
        end_time_in_millis: 1,
        shards_total: 2,
        shards_failed: 0,
        in_progress: true,
        taker: None,
    };
    layout::write_info(
        &edgewit_core::snapshot::store::FsStore::new(&repo.path().join("nightly")),
        &running,
    )
    .unwrap();

    let listed: Value = server.get("/_snapshot/backups/running").await.json();
    let snapshot = &listed["snapshots"][0];
    assert_eq!(snapshot["state"], "IN_PROGRESS", "{listed}");
    assert!(snapshot.get("end_time_in_millis").is_none(), "{listed}");
    for path in ["/_snapshot/_status", "/_snapshot/backups/_status"] {
        let status: Value = server.get(path).await.json();
        let snapshot = &status["snapshots"][0];
        assert_eq!(snapshot["snapshot"], "running", "{path}: {status}");
        assert_eq!(
            snapshot["shards_stats"],
            json!({"initializing": 0, "started": 2, "finalizing": 0, "done": 0, "failed": 0, "total": 2})
        );
        assert_eq!(
            snapshot["indices"]["logs"]["shards"]["1"]["stage"],
            "STARTED"
        );
    }

    let restore = server
        .post("/_snapshot/backups/running/_restore")
        .expect_failure()
        .await;
    assert_eq!(restore.status_code(), 500);
    let error = restore.json::<Value>()["error"].clone();
    assert_eq!(error["type"], "snapshot_restore_exception");
    assert_eq!(
        error["reason"],
        "[backups:running/test-uuid] unsupported snapshot state [IN_PROGRESS]"
    );
    let clone = server
        .put("/_snapshot/backups/running/_clone/copy")
        .json(&json!({"indices": "*"}))
        .expect_failure()
        .await;
    assert_eq!(clone.status_code(), 404);
    assert_eq!(
        clone.json::<Value>()["error"]["type"],
        "snapshot_missing_exception"
    );

    server
        .delete("/_snapshot/backups/running")
        .await
        .assert_status_ok();
    let status: Value = server.get("/_snapshot/_status").await.json();
    assert_eq!(status, json!({"snapshots": []}));
}

/// A snapshot of every index holds the hidden ones too, unless `expand_wildcards` leaves them out.
#[tokio::test]
async fn a_snapshot_holds_hidden_indices() {
    let (server, _data, _repo) = node().await;
    server
        .put("/hid")
        .json(&json!({"settings": {"index.hidden": true}}))
        .await
        .assert_status_ok();
    server
        .put("/_snapshot/r")
        .json(&json!({"type": "fs", "settings": {"location": "r"}}))
        .await
        .assert_status_ok();

    let mut held = Vec::new();
    for (name, body) in [
        ("every", json!({})),
        ("star", json!({"indices": "*"})),
        ("open", json!({"indices": "*", "expand_wildcards": "open"})),
    ] {
        let taken: Value = server
            .put(&format!("/_snapshot/r/{name}?wait_for_completion=true"))
            .json(&body)
            .await
            .json();
        let mut names: Vec<String> =
            serde_json::from_value(taken["snapshot"]["indices"].clone()).unwrap();
        names.sort();
        held.push(names);
    }

    assert_eq!(
        held,
        [vec!["hid", "logs"], vec!["hid", "logs"], vec!["logs"]]
    );
}
