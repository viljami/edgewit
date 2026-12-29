//! ISM's snapshot action at work (ADR 0073): it starts a snapshot of the managed index named by its template and the
//! UTC time, then waits on later runs until the repository lists it as finished.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{Node, node, settled, snapshots};

/// 2023-11-14T22:13:20Z.
pub const NOW: i64 = 1_700_000_000_000;

/// One ISM run at `now`.
pub async fn tick(node: &Node, now: i64) {
    let (engine, app) = node.parts();
    let (state, merges) = (Arc::clone(&node.state), Arc::clone(&node.merges));
    let (data, free) = (node.data_dir(), node.free);
    let failures = tokio::task::spawn_blocking(move || {
        let storage = || {
            let mut storage = edgewit::sm_jobs::local_storage(&engine, &data);
            storage.disk = free.map(|free| (1 << 40, free)).or(storage.disk);
            Ok(vec![storage])
        };
        edgewit::sm_jobs::ism_tick(&engine, &state, &app, &merges, &storage, now)
    })
    .await
    .unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

pub async fn explain(node: &Node) -> Value {
    explain_index(node, "logs").await
}

pub async fn explain_index(node: &Node, index: &str) -> Value {
    let path = format!("/_plugins/_ism/explain/{index}");
    let explained: Value = node.server.get(&path).await.json();
    explained[index].clone()
}

/// Manages `logs` with a policy whose one state takes a snapshot in `repository`, retried `retries` times.
async fn managed(node: &Node, repository: &str, retries: u64) {
    node.server
        .put("/_plugins/_ism/policies/backup")
        .json(&json!({"policy": {
            "description": "snapshot, then done",
            "default_state": "backup",
            "states": [{"name": "backup", "actions": [{
                "retry": {"count": retries, "delay": "1s"},
                "snapshot": {"repository": repository, "snapshot": "{{ctx.index}}-bak"}
            }]}]
        }}))
        .await
        .assert_status(axum::http::StatusCode::CREATED);
    node.server
        .post("/_plugins/_ism/add/logs")
        .json(&json!({"policy_id": "backup"}))
        .await
        .assert_status_ok();
    tick(node, NOW).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_snapshot_action_takes_a_snapshot_of_the_index_and_waits_for_it() {
    let node = node().await;
    managed(&node, "backups", 3).await;

    tick(&node, NOW + 1000).await;
    let explained = explain(&node).await;
    let name = "logs-bak-2023.11.14-22:13:21.000";
    assert_eq!(
        explained["action"]["action_properties"],
        json!({"snapshot_name": name}),
        "{explained}"
    );
    assert_eq!(explained["step"]["name"], "attempt_snapshot", "{explained}");
    assert_eq!(explained["step"]["step_status"], "completed", "{explained}");
    assert_eq!(
        explained["info"],
        json!({"message": "Successfully started snapshot [index=logs]"})
    );

    settled(&node).await;
    let taken = snapshots(&node).await;
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0]["snapshot"], name);
    assert_eq!(taken[0]["indices"], json!(["logs"]));
    assert_eq!(taken[0]["include_global_state"], false);
    assert_eq!(
        taken[0]["metadata"],
        json!({"snapshot_created": "Open Distro for Elasticsearch Index Management"})
    );

    tick(&node, NOW + 2000).await;
    let explained = explain(&node).await;
    assert_eq!(
        explained["step"]["name"], "wait_for_snapshot",
        "{explained}"
    );
    assert_eq!(explained["step"]["step_status"], "completed", "{explained}");
    assert_eq!(
        explained["info"],
        json!({"message": "Successfully created snapshot [index=logs]", "state": "SUCCESS"})
    );

    tick(&node, NOW + 3000).await;
    let explained = explain(&node).await;
    assert_eq!(explained["policy_completed"], true, "{explained}");
    assert_eq!(snapshots(&node).await.len(), 1, "the action ran once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_action_with_a_missing_repository_fails_after_its_retries() {
    let node = node().await;
    managed(&node, "missing", 1).await;

    tick(&node, NOW + 1000).await;
    let explained = explain(&node).await;
    assert_eq!(explained["step"]["name"], "attempt_snapshot", "{explained}");
    assert_eq!(explained["step"]["step_status"], "failed", "{explained}");
    assert_eq!(
        explained["info"]["message"],
        "Failed to create snapshot [index=logs]"
    );
    assert!(
        explained["info"]["cause"]
            .as_str()
            .unwrap()
            .contains("missing"),
        "{explained}"
    );
    assert_eq!(explained["action"]["failed"], false, "{explained}");

    tick(&node, NOW + 2000).await;
    let explained = explain(&node).await;
    assert_eq!(explained["action"]["failed"], true, "{explained}");
    assert_eq!(
        explained["retry_info"],
        json!({"failed": false, "consumed_retries": 0}),
        "as OpenSearch 3.10.1 shows it: the action failed, not the policy"
    );
}
