//! `GET /_cluster/health/{index}` and `level=indices`: the health of some indices.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use reqwest::StatusCode;
use serde_json::json;

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

#[tokio::test]
async fn the_health_of_an_index_counts_its_shards_alone() {
    let name = unique_name("health-of");
    let body = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 1}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let health = ok(
        "GET",
        &format!("/_cluster/health/{name}?wait_for_status=yellow&timeout=10s&level=indices"),
        None,
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(health["status"], "yellow", "{health}");
    assert_eq!(health["active_primary_shards"], 2, "{health}");
    assert_eq!(health["active_shards"], 2, "{health}");
    assert_eq!(health["unassigned_shards"], 2, "{health}");
    assert_eq!(
        health["indices"],
        json!({ name: {
            "status": "yellow",
            "number_of_shards": 2,
            "number_of_replicas": 1,
            "active_primary_shards": 2,
            "active_shards": 2,
            "relocating_shards": 0,
            "initializing_shards": 0,
            "unassigned_shards": 2,
        }}),
    );
}

#[tokio::test]
async fn a_missing_index_is_red_until_the_timeout() {
    let (status, health) = call(
        "GET",
        "/_cluster/health/health-of-no-such-index?timeout=200ms",
        None,
    )
    .await;

    assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{health}");
    assert_eq!(health["status"], "red", "{health}");
    assert_eq!(health["timed_out"], true, "{health}");
    assert_eq!(health["active_primary_shards"], 0, "{health}");
}

#[tokio::test]
async fn level_shards_adds_every_shard_of_every_index() {
    let name = unique_name("health-of-shards");
    let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 1}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let health = ok(
        "GET",
        &format!("/_cluster/health/{name}?wait_for_status=yellow&timeout=10s&level=shards"),
        None,
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(
        health["indices"][&name]["shards"],
        json!({"0": {
            "status": "yellow",
            "primary_active": true,
            "active_shards": 1,
            "relocating_shards": 0,
            "initializing_shards": 0,
            "unassigned_shards": 1,
        }}),
        "{health}"
    );
}
