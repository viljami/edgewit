//! ISM's actions in a cluster (ADR 0152): the manager changes the index for every node, and merges the copies on all of
//! them.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// Puts `logs` under a new policy `name` that runs `actions` once.
async fn manage(cluster: &Cluster, name: &str, actions: Value) {
    let at = cluster.node("c1");
    let policy = json!({"policy": {
        "description": "d", "default_state": "only",
        "states": [{"name": "only", "actions": actions}],
    }});
    let path = format!("/_plugins/_ism/policies/{name}");
    let (status, answer) = cluster
        .call(at, Method::PUT, &path, Some(&policy.to_string()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let body = json!({"policy_id": name}).to_string();
    let (_, added) = cluster
        .call(at, Method::POST, "/_plugins/_ism/add/logs", Some(&body))
        .await;
    assert_eq!(added["updated_indices"], 1, "{added}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_merges_changes_and_closes_an_index_on_every_node() {
    let cluster = Cluster::start_with(|_| {
        vec![("EDGEWIT_ISM__JOB_INTERVAL_SECS".to_owned(), "1".to_owned())]
    })
    .await;
    let at = cluster.logs(REPLICATED).await;
    let actions = json!([
        {"force_merge": {"max_num_segments": 1}},
        {"replica_count": {"number_of_replicas": 0}},
        {"index_priority": {"priority": 3}},
    ]);
    manage(&cluster, "warm", actions).await;

    for node in 0..cluster.nodes.len() {
        cluster
            .wait(node, "/logs/_settings", |shown| {
                let index = &shown["logs"]["settings"]["index"];
                index["blocks"]["write"] == "true"
                    && index["number_of_replicas"] == "0"
                    && index["priority"] == "3"
            })
            .await;
        // Each node lists the segments of its own shards.
        let rows = cluster
            .get(node, "/_cat/segments/logs?format=json&h=shard")
            .await;
        let mut shards: Vec<String> = rows
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["shard"].to_string())
            .collect();
        let listed = shards.len();
        shards.sort();
        shards.dedup();
        assert_eq!(shards.len(), listed, "one segment a shard: {rows}");
    }

    let (status, _) = cluster
        .call(at, Method::POST, "/_plugins/_ism/remove/logs", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    manage(&cluster, "cold", json!([{"close": {}}])).await;
    for node in 0..cluster.nodes.len() {
        cluster
            .wait(
                node,
                "/_cat/indices/logs?format=json&h=status&expand_wildcards=all",
                |rows| rows[0]["status"] == "close",
            )
            .await;
    }
}
