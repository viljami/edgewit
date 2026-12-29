//! Weighted routing in a cluster (ADR 0211): the weights set on one node lead the searches of every node, and the
//! health and the statistics show them. Each node is in a `place` of its own name.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const WEIGHTS: &str = "/_cluster/routing/awareness/place/weights";

/// A cluster with each node in a place of its own name.
async fn places() -> Cluster {
    Cluster::start_with(|_| vec![("node.attr.place".to_owned(), "{name}".to_owned())]).await
}

async fn put(cluster: &Cluster, at: usize, path: &str, body: Value) -> (StatusCode, Value) {
    cluster
        .call(at, Method::PUT, path, Some(&body.to_string()))
        .await
}

async fn set(cluster: &Cluster, at: usize, name: &str, value: Value) {
    let body = json!({"persistent": {name: value}});
    let (status, answer) = put(cluster, at, "/_cluster/settings", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// The nodes whose answers to searches node `at` has timed (ADR 0210), by name.
async fn asked(cluster: &Cluster, at: usize) -> Vec<String> {
    let stats = cluster.get(at, "/_nodes/stats/adaptive_selection").await;
    let nodes = stats["nodes"].as_object().expect("nodes");
    let name = &cluster.nodes[at].name;
    let this = nodes.values().find(|node| node["name"] == name.as_str());
    let timed = this.expect("the node")["adaptive_selection"].as_object();
    let ids = timed.expect("a section").keys();
    let mut names: Vec<String> = ids
        .map(|id| nodes[id]["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    names.sort();
    names
}

async fn fail_opens(cluster: &Cluster, at: usize) -> Value {
    let path = "/_nodes/_local/stats/weighted_routing";
    let stats = cluster.get(at, path).await;
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    node.expect("this node")["weighted_routing"]["stats"]["fail_open_count"].clone()
}

/// Asserts what a load balancer that asks each node for its own health gets: only `n3` is away.
async fn only_n3_is_away(cluster: &Cluster) {
    for node in &cluster.nodes {
        let at = cluster.node(&node.name);
        let path = "/_cluster/health?local=true&ensure_node_weighed_in=true";
        let (status, answer) = cluster.call(at, Method::GET, path, None).await;
        if node.name == "n3" {
            assert_eq!(status, StatusCode::MISDIRECTED_REQUEST, "{answer}");
            let error = &answer["error"];
            assert_eq!(error["type"], "node_weighed_away_exception");
            assert_eq!(error["reason"], "local node is weighed away");
        } else {
            assert_eq!(status, StatusCode::OK, "{}: {answer}", node.name);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_of_weight_0_gets_no_searches() {
    let cluster = places().await;
    let at = cluster.node("c1");
    let attributes = "cluster.routing.allocation.awareness.attributes";
    set(&cluster, at, attributes, json!("place")).await;
    let index = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 2}});
    cluster.logs(&index.to_string()).await;
    let away = json!({"weights": {"n1": "1", "n2": "1", "n3": "0"}, "_version": -1});
    let (status, answer) = put(&cluster, at, WEIGHTS, away.clone()).await;
    assert_eq!(
        (status, &answer),
        (StatusCode::OK, &json!({"acknowledged": true}))
    );
    let expected = json!({
        "weights": {"n1": "1.0", "n2": "1.0", "n3": "0.0"},
        "_version": 0,
        "discovered_cluster_manager": true,
    });
    for node in 0..4 {
        cluster
            .wait(node, WEIGHTS, |shown| *shown == expected)
            .await;
    }
    let (status, late) = put(&cluster, at, WEIGHTS, away).await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    let some = json!({"weights": {"n1": "1", "n2": "1"}, "_version": 0});
    let (status, missing) = put(&cluster, at, WEIGHTS, some).await;
    assert_eq!(status, StatusCode::CONFLICT, "{missing}");
    assert_eq!(
        missing["error"]["reason"],
        "weight for [n3] is not set and it is part of forced awareness value or a routing node has this attribute."
    );

    // From each node, also from `n3` itself.
    for node in 0..4 {
        for turn in 0..8 {
            let preference = [String::new(), format!("?preference=me{turn}")];
            let path = format!("/logs/_search{}", preference[turn % 2]);
            let found = cluster.get(node, &path).await;
            assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
        }
        assert_eq!(asked(&cluster, node).await, ["n1", "n2"], "from {node}");
    }
    only_n3_is_away(&cluster).await;

    let health = cluster
        .get(at, "/_cluster/health?level=awareness_attributes")
        .await;
    let place = |weight: f64| {
        json!({
            "active_shards": 1,
            "initializing_shards": 0,
            "relocating_shards": 0,
            "unassigned_shards": -1,
            "data_nodes": 1,
            "weight": weight,
        })
    };
    assert_eq!(
        health["awareness_attributes"],
        json!({"place": {"n1": place(1.0), "n2": place(1.0), "n3": place(0.0)}})
    );
    let state = cluster.get(at, "/_cluster/state/metadata").await;
    assert_eq!(
        state["metadata"]["weighted_shard_routing"],
        json!({"awareness": {"place": {"n1": 1.0, "n2": 1.0, "n3": 0.0}}, "_version": 0})
    );

    let version = json!({"_version": 0}).to_string();
    let (status, answer) = cluster
        .call(at, Method::DELETE, WEIGHTS, Some(&version))
        .await;
    assert_eq!(
        (status, &answer),
        (StatusCode::OK, &json!({"acknowledged": true}))
    );
    cluster
        .wait(at, WEIGHTS, |shown| shown["weights"] == json!({}))
        .await;
    for _ in 0..6 {
        cluster.get(at, "/logs/_search").await;
    }
    assert_eq!(asked(&cluster, at).await, ["n1", "n2", "n3"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shard_only_a_place_of_weight_0_has_is_read_unless_told_not_to() {
    let cluster = places().await;
    let at = cluster.node("c1");
    let index = json!({"settings": {
        "number_of_shards": 1,
        "number_of_replicas": 0,
        "index.routing.allocation.require._name": "n3",
    }});
    cluster.logs(&index.to_string()).await;
    let attributes = "cluster.routing.allocation.awareness.attributes";
    set(&cluster, at, attributes, json!("place")).await;
    let away = json!({"weights": {"n1": "1", "n2": "1", "n3": "0"}, "_version": -1});
    let (status, answer) = put(&cluster, at, WEIGHTS, away).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster
        .wait(at, WEIGHTS, |shown| shown["_version"] == 0)
        .await;

    assert_eq!(fail_opens(&cluster, at).await, 0);
    assert_eq!(cluster.get(at, "/logs/_count").await["count"], 10);
    assert_eq!(fail_opens(&cluster, at).await, 1);

    let open = "cluster.routing.weighted.fail_open";
    set(&cluster, at, open, json!(false)).await;
    let (status, refused) = cluster.call(at, Method::GET, "/logs/_search", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert_eq!(refused["error"]["reason"], "all shards failed");
    assert_eq!(cluster.get(at, "/logs/_doc/1").await["found"], true);

    let named = "/logs/_search?preference=_only_nodes:n3";
    let (status, refused) = cluster.call(at, Method::GET, named, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let strict = "cluster.routing.weighted.strict";
    set(&cluster, at, strict, json!(false)).await;
    let found = cluster.get(at, named).await;
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
}
