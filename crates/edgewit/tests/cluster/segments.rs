//! Segment replication (ADR 0100): the replicas of an index with `index.replication.type: SEGMENT` copy their
//! primary's segments at each refresh instead of indexing, and one that takes over holds every acknowledged write.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// `logs` with one shard and a replica that copies its primary's segments.
const SEGMENTS: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":1,
    "replication":{"type":"SEGMENT"},"unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

/// Writes documents `from..to` to `logs` through node `at`, with `params` on each request.
async fn write(cluster: &Cluster, at: usize, (from, to): (u32, u32), params: &str) {
    for n in from..to {
        let (status, written) = cluster
            .call(
                at,
                Method::PUT,
                &format!("/logs/_doc/{n}{params}"),
                Some(&json!({"n": n, "tag": "late"}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
    }
}

fn count(counted: &Value) -> (&Value, &Value) {
    (&counted["count"], &counted["_shards"]["failed"])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_segment_replica_searches_what_its_primary_refreshed() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(SEGMENTS).await;
    let settings = cluster.get(coordinator, "/logs/_settings").await;
    assert_eq!(
        settings["logs"]["settings"]["index"]["replication"]["type"], "SEGMENT",
        "{settings}"
    );

    write(&cluster, coordinator, (10, 15), "?refresh=true").await;
    let on_replica = cluster
        .get(coordinator, "/logs/_count?preference=_replica")
        .await;
    assert_eq!(count(&on_replica), (&json!(15), &json!(0)), "{on_replica}");

    write(&cluster, coordinator, (15, 20), "").await;
    cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            rows.as_array()
                .is_some_and(|rows| rows.len() == 2 && rows.iter().all(|row| row["docs"] == "20"))
        })
        .await;
    let found = cluster
        .get(
            coordinator,
            "/logs/_search?preference=_replica&q=tag:late&size=0",
        )
        .await;
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_segment_replica_that_takes_over_holds_every_acknowledged_write() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(SEGMENTS).await;
    let (status, set) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/logs/_settings",
            Some(r#"{"index":{"refresh_interval":"-1"}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    // Acknowledged on both copies, but in no segment the replica has copied.
    write(&cluster, coordinator, (10, 15), "").await;

    let shards = cluster
        .get(coordinator, "/_cat/shards/logs?format=json")
        .await;
    let primary = shards
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["prirep"] == "p")
        .and_then(|row| row["node"].as_str())
        .map_or_else(
            || panic!("a primary in {shards}"),
            |name| cluster.node(name),
        );
    cluster.stop(primary).await;
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["number_of_nodes"] == 3 && health["active_primary_shards"] == 1
        })
        .await;
    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");

    let counted = cluster.get(coordinator, "/logs/_count").await;
    assert_eq!(count(&counted), (&json!(15), &json!(0)), "{counted}");
    let late = cluster.get(coordinator, "/logs/_doc/14").await;
    assert_eq!(late["_source"]["n"], 14, "{late}");
}
