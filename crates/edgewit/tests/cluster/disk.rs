//! Disk-aware allocation in a cluster (ADR 0054): the manager measures each data node's disk, and a replica goes
//! only to a node below the low watermark.

use std::time::Duration;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

/// Sets `settings` as persistent cluster settings through node `at`.
async fn set(cluster: &Cluster, at: usize, settings: &Value) {
    let body = json!({ "persistent": settings }).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn replicas_wait_while_every_disk_is_past_the_low_watermark() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    // Every disk has something on it, so each is past a low watermark of 0%; none is past 100%.
    set(
        &cluster,
        coordinator,
        &json!({
            "cluster.info.update.interval": "1s",
            "cluster.routing.allocation.disk.watermark.low": "0%",
            "cluster.routing.allocation.disk.watermark.high": "100%",
            "cluster.routing.allocation.disk.watermark.flood_stage": "100%",
        }),
    )
    .await;
    // The manager measures every second; give it a few.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let body = json!({"index": {"number_of_replicas": 1}}).to_string();
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/logs/_settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "yellow"
        })
        .await;
    assert_eq!(health["active_primary_shards"], 3, "{health}");
    assert_eq!(health["unassigned_shards"], 3, "{health}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let health = cluster.get(coordinator, "/_cluster/health").await;
    assert_eq!(
        health["unassigned_shards"], 3,
        "the replicas still wait: {health}"
    );

    set(
        &cluster,
        coordinator,
        &json!({ "cluster.routing.allocation.disk.watermark.low": "100%" }),
    )
    .await;
    // No disk is past a low watermark of 100%: the replicas are allocated.
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    assert_eq!(health["active_shards"], 6, "{health}");
}
