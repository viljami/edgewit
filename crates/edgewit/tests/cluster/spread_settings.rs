//! The settings that say how copies are spread over the nodes (ADR 0458), in a cluster.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const PREFIX: &str = "cluster.routing.allocation";

impl Cluster {
    async fn set_allocation(&self, at: usize, name: &str, value: Value) {
        let body = json!({"transient": {(format!("{PREFIX}.{name}")): value}}).to_string();
        let path = "/_cluster/settings";
        let (status, answer) = self.call(at, Method::PUT, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    /// How many copies of `logs` node `name` holds.
    async fn copies_on(&self, at: usize, name: &str) -> usize {
        let rows = self.get(at, "/_cat/shards/logs?format=json").await;
        let rows = rows.as_array().expect("rows").iter();
        rows.filter(|row| row["node"] == name).count()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_copy_moves_while_none_may() {
    let mut cluster = Cluster::start().await;
    let at = cluster
        .logs(r#"{"settings":{"number_of_shards":6,"number_of_replicas":0},"mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#)
        .await;
    cluster
        .set_allocation(at, "cluster_concurrent_rebalance", json!(0))
        .await;
    cluster.add_data_node("n4");
    cluster.wait_for_nodes(at, 5).await;

    let body = json!({"index": "logs", "shard": 0, "primary": true}).to_string();
    let path = "/_cluster/allocation/explain";
    let (_, explained) = cluster.call(at, Method::GET, path, Some(&body)).await;

    assert_eq!(
        explained["can_rebalance_cluster"], "throttled",
        "{explained}"
    );
    let decision = json!([{
        "decider": "concurrent_rebalance",
        "decision": "THROTTLE",
        "explanation": "reached the limit of concurrently rebalancing shards [0], cluster setting \
                        [cluster.routing.allocation.cluster_concurrent_rebalance=0]",
    }]);
    assert_eq!(explained["can_rebalance_cluster_decisions"], decision);
    assert_eq!(explained["can_rebalance_to_other_node"], "throttled");
    assert_eq!(
        explained["rebalance_explanation"],
        "rebalancing is throttled"
    );
    assert_eq!(cluster.copies_on(at, "n4").await, 0);

    cluster
        .set_allocation(at, "cluster_concurrent_rebalance", Value::Null)
        .await;

    let path = "/_cat/shards/logs?format=json";
    let on_the_new = |rows: &Value| {
        let mut rows = rows.as_array().into_iter().flatten();
        rows.any(|row| row["node"] == "n4" && row["state"] == "STARTED")
    };
    cluster.wait(at, path, on_the_new).await;
}

/// All nodes of the test run on one host.
#[tokio::test(flavor = "multi_thread")]
async fn no_two_copies_go_to_one_host_when_told() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    cluster
        .set_allocation(at, "same_shard.host", json!(true))
        .await;
    let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 1}}).to_string();
    let path = "/logs?wait_for_active_shards=1";
    let (status, created) = cluster.call(at, Method::PUT, path, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{created}");

    let body = json!({"index": "logs", "shard": 0, "primary": false}).to_string();
    let path = "/_cluster/allocation/explain";
    let (_, explained) = cluster.call(at, Method::GET, path, Some(&body)).await;

    let nodes = explained["node_allocation_decisions"].as_array();
    let deciders = nodes
        .into_iter()
        .flatten()
        .filter_map(|node| node["deciders"].as_array());
    let refusals: Vec<&str> = deciders
        .flatten()
        .filter(|decider| decider["decider"] == "same_shard")
        .filter_map(|decider| decider["explanation"].as_str())
        .collect();
    let of_host = |why: &&&str| {
        why.starts_with("a copy of this shard is already allocated to host address [127.0.0.1], on node [")
            && why.ends_with(
                "], and [cluster.routing.allocation.same_shard.host] is [true] which forbids more than one node on this \
                 host from holding a copy of this shard",
            )
    };
    assert_eq!(refusals.len(), 3, "{explained}");
    assert_eq!(refusals.iter().filter(of_host).count(), 2, "{refusals:?}");

    cluster
        .set_allocation(at, "same_shard.host", Value::Null)
        .await;
    let path = "/_cluster/health/logs";
    cluster
        .wait(at, path, |health| health["status"] == "green")
        .await;
}
