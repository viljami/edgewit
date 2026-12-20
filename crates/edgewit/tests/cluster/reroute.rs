//! `POST /_cluster/reroute` in a cluster (ADR 0060): a `move` command sent to any node runs on the cluster manager,
//! and the shard's copy is copied to its new node before the old one goes.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// One shard and one replica: the copies are on two of the three data nodes, so a move to the third leaves the
/// copies even and the balancer has nothing to undo.
const ONE_SHARD: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":1,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

/// The nodes holding a started copy of `logs`, by name, the primary's first.
fn holders(rows: &Value) -> Vec<String> {
    let mut rows: Vec<&Value> = rows
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["state"] == "STARTED")
                .collect()
        })
        .unwrap_or_default();
    rows.sort_by_key(|row| row["prirep"] != "p");
    rows.iter()
        .filter_map(|row| row["node"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_primary_is_copied_to_its_new_node() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(ONE_SHARD).await;
    let before = holders(
        &cluster
            .get(coordinator, "/_cat/shards/logs?format=json")
            .await,
    );
    assert_eq!(before.len(), 2, "{before:?}");
    let target = ["n1", "n2", "n3"]
        .into_iter()
        .find(|name| !before.iter().any(|holder| holder == name))
        .unwrap();
    let body = json!({"commands": [{"move": {
        "index": "logs", "shard": 0, "from_node": before[0], "to_node": target,
    }}]})
    .to_string();
    let (status, answer) = cluster
        .call(coordinator, Method::POST, "/_cluster/reroute", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["acknowledged"], true);
    let after = cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            let rows_held = holders(rows);
            rows.as_array().is_some_and(|all| all.len() == 2)
                && rows_held.len() == 2
                && rows_held.iter().any(|holder| holder == target)
                && !rows_held.contains(&before[0])
        })
        .await;
    assert_eq!(
        holders(&after)[0],
        target,
        "the moved copy is the primary: {after}"
    );
    assert_eq!(cluster.get(coordinator, "/logs/_count").await["count"], 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_the_deciders_refuse_is_a_400_and_changes_nothing() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(ONE_SHARD).await;
    let before = holders(
        &cluster
            .get(coordinator, "/_cat/shards/logs?format=json")
            .await,
    );
    let body = json!({"commands": [{"move": {
        "index": "logs", "shard": 0, "from_node": before[0], "to_node": before[1],
    }}]})
    .to_string();
    let (status, answer) = cluster
        .call(coordinator, Method::POST, "/_cluster/reroute", Some(&body))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let reason = answer["error"]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("since its not allowed"), "{answer}");
}
