//! Snapshot management policies at work (ADR 0072): at each trigger time a policy takes a snapshot through the
//! node's own API, tagged with the policy, and its deletion keeps only `max_count` of them. The clock is the test's.

use serde_json::{Value, json};

use crate::{Node, node, settled, snapshots};

const HOUR: i64 = 3_600_000;

/// One step of every policy at `now`.
async fn tick(node: &Node, now: i64) {
    let (engine, app) = node.parts();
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

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_takes_snapshots_on_schedule_and_keeps_max_count() {
    let node = node().await;
    node.server
        .post("/_plugins/_sm/policies/hourly")
        .json(&json!({
            "creation": {"schedule": {"cron": {"expression": "0 * * * *", "timezone": "UTC"}}},
            "deletion": {
                "schedule": {"cron": {"expression": "30 * * * *", "timezone": "UTC"}},
                "condition": {"max_count": 2}
            },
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
        if hour < 2 {
            tick(&node, at + HOUR / 2).await;
            let kept = i64::try_from(snapshots(&node).await.len()).unwrap();
            assert_eq!(kept, hour + 1, "no more than `max_count`");
        }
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

    // Half past the third hour: the oldest of the three goes. No snapshot runs, so the count is exact.
    tick(&node, first + 2 * HOUR + HOUR / 2).await;
    assert_eq!(snapshots(&node).await, taken[1..]);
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
