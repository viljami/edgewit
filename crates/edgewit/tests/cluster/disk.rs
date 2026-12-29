//! Disk-aware allocation in a cluster (ADR 0054): the manager measures each data node's disk, and a replica goes
//! only to a node below the low watermark; an index with a copy on a disk past the flood stage is blocked (ADR 0056), and new
//! indices are while every disk is past the high watermark (ADR 0471).

use std::time::Duration;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

/// After this the manager has measured the disks once more: it does so every 10 seconds at most.
const MEASURED: Duration = Duration::from_secs(13);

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
            "cluster.info.update.interval": "10s",
            "cluster.routing.allocation.disk.watermark.low": "0%",
            "cluster.routing.allocation.disk.watermark.high": "100%",
            "cluster.routing.allocation.disk.watermark.flood_stage": "100%",
        }),
    )
    .await;
    tokio::time::sleep(MEASURED).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_flooded_disk_blocks_writes_until_it_has_room_again() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let watermarks = |at: &str| {
        json!({
            "cluster.info.update.interval": "10s",
            "cluster.routing.allocation.disk.watermark.low": at,
            "cluster.routing.allocation.disk.watermark.high": at,
            "cluster.routing.allocation.disk.watermark.flood_stage": at,
        })
    };
    // Every disk has something on it, so each is past a flood stage of 0%.
    set(&cluster, coordinator, &watermarks("0%")).await;
    let blocked = |settings: &Value| {
        settings["logs"]["settings"]["index"]["blocks"]["read_only_allow_delete"] == "true"
    };
    cluster.wait(coordinator, "/logs/_settings", blocked).await;
    let body = json!({"n": 100}).to_string();
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/logs/_doc/100", Some(&body))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{answer}");
    assert_eq!(
        answer["error"]["type"], "cluster_block_exception",
        "{answer}"
    );
    let (status, answer) = cluster
        .call(coordinator, Method::DELETE, "/logs/_doc/1", None)
        .await;
    assert_eq!(status, StatusCode::OK, "deletes go on: {answer}");

    set(&cluster, coordinator, &watermarks("100%")).await;
    cluster
        .wait(coordinator, "/logs/_settings", |settings| {
            !blocked(settings)
        })
        .await;
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, "/logs/_doc/100", Some(&body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_index_is_made_while_every_disk_is_past_the_high_watermark() {
    const BLOCK: &str = "cluster.blocks.create_index";
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let settings = |at: &str, releases: bool| {
        json!({
            "cluster.info.update.interval": "10s",
            "cluster.blocks.create_index.auto_release": releases,
            "cluster.routing.allocation.disk.watermark.low": at,
            "cluster.routing.allocation.disk.watermark.high": at,
            "cluster.routing.allocation.disk.watermark.flood_stage": "100%",
        })
    };
    let path = "/_cluster/settings?flat_settings=true";
    let is_blocked = |answer: &Value| answer["persistent"][BLOCK] == "true";
    set(&cluster, coordinator, &settings("0%", false)).await;
    cluster.wait(coordinator, path, is_blocked).await;
    let (status, answer) = cluster.call(coordinator, Method::PUT, "/new", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"]["type"], "index_create_block_exception");

    // The disks have room again, but the block stays until somebody releases it.
    set(&cluster, coordinator, &settings("100%", false)).await;
    tokio::time::sleep(MEASURED).await;
    let kept = cluster.get(coordinator, path).await;
    assert!(is_blocked(&kept), "{kept}");

    set(&cluster, coordinator, &settings("100%", true)).await;
    cluster
        .wait(coordinator, path, |answer| !is_blocked(answer))
        .await;
    let (status, answer) = cluster.call(coordinator, Method::PUT, "/new", None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}
