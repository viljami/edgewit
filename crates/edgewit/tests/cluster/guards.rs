//! The cluster settings that protect a cluster, on every node of it (ADR 0133): the blocks and the shard limit, which
//! copies may be allocated, and transient settings that outlive the manager that took them.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

async fn set(cluster: &Cluster, at: usize, scope: &str, settings: Value) {
    let body = json!({ scope: settings }).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transient_block_holds_on_every_node_and_outlives_the_manager() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    set(
        &cluster,
        coordinator,
        "transient",
        json!({"cluster.blocks.read_only": true}),
    )
    .await;
    let refused = |answer: &Value| {
        assert_eq!(
            answer["error"]["reason"], "blocked by: [FORBIDDEN/6/cluster read-only (api)];",
            "{answer}"
        );
    };
    let doc = Some(r#"{"n":1}"#);
    for at in 0..cluster.nodes.len() {
        let (status, answer) = cluster.call(at, Method::PUT, "/logs/_doc/1", doc).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        refused(&answer);
        let settings = cluster
            .get(at, "/_cluster/settings?flat_settings=true")
            .await;
        assert_eq!(settings["transient"]["cluster.blocks.read_only"], "true");
    }

    let manager = cluster.manager(coordinator).await;
    cluster.stop(cluster.node(&manager)).await;
    cluster.wait_for_nodes(coordinator, 3).await;
    let (_, answer) = cluster
        .call(coordinator, Method::PUT, "/logs/_doc/1", doc)
        .await;
    refused(&answer);
    set(
        &cluster,
        coordinator,
        "transient",
        json!({"cluster.blocks.read_only": null}),
    )
    .await;
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/logs/_doc/1", doc)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_copies_allowed_are_allocated_and_every_data_node_adds_to_the_shard_limit() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    set(
        &cluster,
        coordinator,
        "persistent",
        json!({"cluster.routing.allocation.enable": "primaries", "cluster.max_shards_per_node": 2}),
    )
    .await;
    let index = |shards: u32| {
        json!({"settings": {"number_of_shards": shards, "number_of_replicas": 1}}).to_string()
    };
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/wide", Some(&index(4)))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["reason"],
        "Validation Failed: 1: this action would add [8] total LOCAL_ONLY shards, but this cluster currently has \
         [0]/[6] maximum LOCAL_ONLY shards open;"
    );
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/logs", Some(&index(3)))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["active_primary_shards"] == 3
        })
        .await;
    assert_eq!(health["unassigned_shards"], 3, "{health}");
    let explained = cluster
        .get(coordinator, "/_cluster/allocation/explain")
        .await;
    let nodes = explained["node_allocation_decisions"].as_array().unwrap();
    for node in nodes {
        assert!(
            node["deciders"].as_array().unwrap().contains(&json!({
                "decider": "enable",
                "decision": "NO",
                "explanation": "replica allocations are forbidden due to cluster setting \
                                [cluster.routing.allocation.enable=primaries]",
            })),
            "{explained}"
        );
    }

    set(
        &cluster,
        coordinator,
        "persistent",
        json!({"cluster.routing.allocation.enable": null}),
    )
    .await;
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
}
