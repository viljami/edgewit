//! Allocation awareness in a cluster (ADR 0058): with a forced zone that has no nodes, a replica is not crowded into
//! the zone its primary is in; it waits unassigned until the forced zone is lifted.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

async fn set(cluster: &Cluster, at: usize, settings: Value) {
    let body = json!({ "persistent": settings }).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forced_zone_without_nodes_keeps_replicas_unassigned() {
    let cluster =
        Cluster::start_with(|_| vec![("node.attr.zone".to_owned(), "z1".to_owned())]).await;
    let coordinator = cluster.node("c1");
    set(
        &cluster,
        coordinator,
        json!({
            "cluster.routing.allocation.awareness.attributes": "zone",
            "cluster.routing.allocation.awareness.force.zone.values": "z1,z2",
        }),
    )
    .await;
    let (status, created) = cluster
        .call(coordinator, Method::PUT, "/logs", Some(REPLICATED))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["active_primary_shards"] == 3
        })
        .await;
    assert_eq!(health["status"], "yellow", "{health}");
    assert_eq!(health["active_shards"], 3, "{health}");
    assert_eq!(health["unassigned_shards"], 3, "{health}");

    set(
        &cluster,
        coordinator,
        json!({"cluster.routing.allocation.awareness.force.zone.values": null}),
    )
    .await;
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
}
