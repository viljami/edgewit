//! Allocation filters in a cluster (ADR 0057): excluding a node by name empties it, as an operator does before
//! taking a node out, and lifting the exclusion lets it take copies again.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// How many copies of `logs` each node holds, by `_cat/shards`.
async fn held_by(cluster: &Cluster, at: usize, name: &str) -> usize {
    let rows = cluster.get(at, "/_cat/shards/logs?format=json").await;
    rows.as_array()
        .unwrap()
        .iter()
        .filter(|row| row["node"] == name && row["state"] == "STARTED")
        .count()
}

async fn exclude(cluster: &Cluster, at: usize, names: Value) {
    let body =
        json!({"persistent": {"cluster.routing.allocation.exclude._name": names}}).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_excluded_node_hands_its_copies_to_the_others() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let leaving = cluster.follower().await;
    let name = cluster.nodes[leaving].name.clone();
    assert!(held_by(&cluster, coordinator, &name).await > 0);

    exclude(&cluster, coordinator, json!(name)).await;
    cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            let rows = rows.as_array().map_or(&[][..], Vec::as_slice);
            rows.len() == 6
                && rows
                    .iter()
                    .all(|row| row["state"] == "STARTED" && row["node"] != name.as_str())
        })
        .await;
    let health = cluster.get(coordinator, "/_cluster/health").await;
    assert_eq!(health["status"], "green", "{health}");
    assert_eq!(cluster.get(coordinator, "/logs/_count").await["count"], 10);

    exclude(&cluster, coordinator, Value::Null).await;
    cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            rows.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["node"] == name.as_str() && row["state"] == "STARTED")
            })
        })
        .await;
}
