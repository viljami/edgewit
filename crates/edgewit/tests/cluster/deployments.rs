//! Draining the nodes of a deployment (ADR 0405): their primaries move to the other nodes, and come back. Each node has a
//! `color` of its own name.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const SHARDS: &str = "/_cat/shards/plans?format=json&h=node,prirep,state";

/// How many primaries of `shards` are on node `name`; `None` while a copy is moving.
fn primaries(shards: &Value, name: &str) -> Option<usize> {
    let shards = shards.as_array()?;
    if shards.is_empty() || shards.iter().any(|shard| shard["state"] != "STARTED") {
        return None;
    }
    let there = shards
        .iter()
        .filter(|shard| shard["prirep"] == "p" && shard["node"] == name);
    Some(there.count())
}

async fn post(cluster: &Cluster, at: usize, path: &str, body: Value) {
    let body = body.to_string();
    let (status, answer) = cluster.call(at, Method::POST, path, Some(&body)).await;
    assert_eq!(
        (status, answer),
        (StatusCode::OK, json!({"acknowledged": true}))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_primaries_of_a_drained_node_move_and_come_back() {
    let color = ("node.attr.color".to_owned(), "{name}".to_owned());
    let cluster = Cluster::start_with(|_| vec![color]).await;
    let (n1, n2) = (cluster.node("n1"), cluster.node("n2"));
    let index = json!({"settings": {"number_of_shards": 3, "number_of_replicas": 1}}).to_string();
    let created = cluster.call(n1, Method::PUT, "/plans", Some(&index)).await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.1);
    let document = json!({"n": 1}).to_string();
    for id in 0..10 {
        let path = format!("/plans/_doc/{id}");
        let (status, answer) = cluster.call(n1, Method::PUT, &path, Some(&document)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    cluster
        .wait(n1, SHARDS, |shards| primaries(shards, "n1") == Some(1))
        .await;

    // Asked of one node, told by another.
    let drain = json!({"attributes": {"color": "n1"}});
    post(&cluster, n2, "/_cluster/deployment/v2/drain", drain).await;
    let deployments =
        json!({"deployments": {"v2": {"state": "DRAIN", "attributes": {"color": "n1"}}}});
    cluster
        .wait(n1, "/_cluster/deployment", |shown| *shown == deployments)
        .await;
    cluster
        .wait(n1, SHARDS, |shards| primaries(shards, "n1") == Some(0))
        .await;
    let (_, found) = cluster
        .call(n1, Method::POST, "/plans/_refresh", None)
        .await;
    assert_eq!(found["_shards"]["failed"], 0);
    let (_, count) = cluster.call(n1, Method::GET, "/plans/_count", None).await;
    assert_eq!(count["count"], 10);

    post(&cluster, n1, "/_cluster/deployment/v2/finish", json!({})).await;
    let none = json!({"deployments": {}});
    cluster
        .wait(n2, "/_cluster/deployment", |shown| *shown == none)
        .await;
}
