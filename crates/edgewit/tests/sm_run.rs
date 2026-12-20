//! Snapshot management policies at work (ADR 0072): at each trigger time a policy takes a snapshot through the
//! node's own API, tagged with the policy, and its deletion keeps only `max_count` of them. The clock is the test's.

use std::sync::Arc;

use axum::Router;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

const HOUR: i64 = 3_600_000;

struct Node {
    engine: Arc<Engine>,
    app: Router,
    server: TestServer,
    _dirs: (TempDir, TempDir),
}

async fn node() -> Node {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Arc::new(Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    ));
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let app = edgewit::app(Arc::clone(&engine));
    let server = TestServer::new(app.clone());
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "b"}}))
        .await
        .assert_status_ok();
    server.put("/logs").await.assert_status_ok();
    Node {
        engine,
        app,
        server,
        _dirs: (data, repo),
    }
}

/// One step of every policy at `now`.
async fn tick(node: &Node, now: i64) {
    let (engine, app) = (Arc::clone(&node.engine), node.app.clone());
    tokio::task::spawn_blocking(move || edgewit::sm_jobs::tick(&engine, &app, now))
        .await
        .unwrap();
}

async fn explain(node: &Node) -> Value {
    let explained: Value = node
        .server
        .get("/_plugins/_sm/policies/hourly/_explain")
        .await
        .json();
    explained["policies"][0].clone()
}

async fn snapshots(node: &Node) -> Vec<Value> {
    let listed: Value = node.server.get("/_snapshot/backups/_all").await.json();
    listed["snapshots"].as_array().cloned().unwrap_or_default()
}

/// Waits until no snapshot of the repository is running.
async fn settled(node: &Node) {
    for _ in 0..200 {
        if snapshots(node)
            .await
            .iter()
            .all(|snapshot| snapshot["state"] != "IN_PROGRESS")
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("a snapshot never finished");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_takes_snapshots_on_schedule_and_keeps_max_count() {
    let node = node().await;
    node.server
        .post("/_plugins/_sm/policies/hourly")
        .json(&json!({
            "creation": {"schedule": {"cron": {"expression": "0 * * * *", "timezone": "UTC"}}},
            "deletion": {"condition": {"max_count": 2}},
            "snapshot_config": {"repository": "backups", "indices": "logs", "include_global_state": "false"}
        }))
        .await
        .assert_status(axum::http::StatusCode::CREATED);
    let first = explain(&node).await["creation"]["trigger"]["time"]
        .as_i64()
        .unwrap();

    tick(&node, first - 1).await;
    assert!(
        snapshots(&node).await.is_empty(),
        "nothing before the trigger time"
    );

    for hour in 0..3 {
        let at = first + hour * HOUR;
        tick(&node, at).await;
        let explained = explain(&node).await;
        assert_eq!(
            explained["creation"]["current_state"], "CREATING",
            "{explained}"
        );
        assert_eq!(
            explained["creation"]["trigger"]["time"],
            at + HOUR,
            "{explained}"
        );
        settled(&node).await;
        tick(&node, at + 1000).await;
        let explained = explain(&node).await;
        assert_eq!(
            explained["creation"]["current_state"], "CREATION_START",
            "{explained}"
        );
        assert_eq!(
            explained["creation"]["latest_execution"]["status"], "SUCCESS",
            "{explained}"
        );
    }
    let taken = snapshots(&node).await;
    assert_eq!(taken.len(), 3);
    for snapshot in &taken {
        assert!(
            snapshot["snapshot"]
                .as_str()
                .unwrap()
                .starts_with("hourly-"),
            "{snapshot}"
        );
        assert_eq!(snapshot["metadata"], json!({"sm_policy": "hourly"}));
        assert_eq!(snapshot["indices"], json!(["logs"]));
        assert_eq!(snapshot["include_global_state"], false);
    }

    // The fourth hour: a fourth snapshot starts, and the oldest finished one goes.
    tick(&node, first + 3 * HOUR).await;
    settled(&node).await;
    let names: Vec<String> = snapshots(&node)
        .await
        .iter()
        .map(|snapshot| snapshot["snapshot"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        !names.contains(&taken[0]["snapshot"].as_str().unwrap().to_owned()),
        "{names:?}"
    );
    let explained = explain(&node).await;
    assert_eq!(
        explained["deletion"]["latest_execution"]["status"], "SUCCESS",
        "{explained}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_with_a_missing_repository_retries_then_fails() {
    let node = node().await;
    node.server
        .post("/_plugins/_sm/policies/hourly")
        .json(&json!({
            "creation": {"schedule": {"cron": {"expression": "0 * * * *"}}},
            "snapshot_config": {"repository": "missing"}
        }))
        .await
        .assert_status(axum::http::StatusCode::CREATED);
    let mut at = explain(&node).await["creation"]["trigger"]["time"]
        .as_i64()
        .unwrap();
    tick(&node, at).await;
    let explained = explain(&node).await;
    assert_eq!(
        explained["creation"]["latest_execution"]["status"], "RETRYING",
        "{explained}"
    );
    assert_eq!(explained["creation"]["retry"]["count"], 3, "{explained}");
    assert!(
        explained["creation"]["latest_execution"]["info"]["cause"]
            .as_str()
            .unwrap()
            .contains("missing"),
        "{explained}"
    );
    for _ in 0..3 {
        at += 60_000;
        tick(&node, at).await;
    }
    let explained = explain(&node).await;
    assert_eq!(
        explained["creation"]["latest_execution"]["status"], "FAILED",
        "{explained}"
    );
}
