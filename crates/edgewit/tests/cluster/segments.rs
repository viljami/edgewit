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

    // An index whose replica indexes for itself is not listed.
    let documents = r#"{"settings":{"number_of_shards":1,"number_of_replicas":1}}"#;
    let (status, created) = cluster
        .call(coordinator, Method::PUT, "/documents", Some(documents))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let green = "/_cluster/health/documents?wait_for_status=green";
    let health = cluster.get(coordinator, green).await;
    assert_eq!(health["status"], "green", "{health}");

    // As a two-node OpenSearch 3.10.1 lists a replica that has caught up.
    let mut listed = cluster
        .get(coordinator, "/_cat/segment_replication?format=json&time=ms")
        .await;
    let row = listed[0].as_object_mut().expect("one replica");
    let took = row.remove("last_completed_lag").expect("the last copy");
    assert!(
        took.as_str().is_some_and(|ms| ms.parse::<u64>().is_ok()),
        "{took}"
    );
    assert!(row["target_node"].as_str().unwrap().starts_with('n'));
    row.remove("target_node");
    assert_eq!(
        listed,
        json!([{
            "shardId": "[logs][0]",
            "target_host": "127.0.0.1",
            "checkpoints_behind": "0",
            "bytes_behind": "0b",
            "current_lag": "0",
            "rejected_requests": "0",
        }])
    );
    for none in ["?active_only=true", "?shards=1"] {
        let path = format!("/_cat/segment_replication/logs{none}&format=json");
        assert_eq!(cluster.get(coordinator, &path).await, json!([]), "{none}");
    }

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

    // How long the last copy took comes from the replica's own node. One may take less than a millisecond.
    let path = "/_cat/segment_replication?h=last_completed_lag&time=ms&format=json";
    let mut listed = json!([]);
    for next in 20..120 {
        write(&cluster, coordinator, (next, next + 1), "?refresh=true").await;
        listed = cluster.get(coordinator, path).await;
        if listed[0]["last_completed_lag"] != "0" {
            break;
        }
    }
    assert_ne!(listed[0]["last_completed_lag"], "0", "{listed}");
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

/// Its files are away while the primary tells it of a commit, so that copy fails. Nothing else is written or refreshed
/// later: it looks for the commit by itself (ADR 0476).
#[tokio::test(flavor = "multi_thread")]
async fn a_segment_replica_that_missed_a_commit_looks_for_it() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(SEGMENTS).await;
    let shards = cluster
        .get(coordinator, "/_cat/shards/logs?format=json")
        .await;
    let rows = shards.as_array().expect("shards");
    let replica = rows.iter().find(|row| row["prirep"] == "r");
    let replica = cluster.node(replica.expect("a replica")["node"].as_str().unwrap());
    let settings = cluster.get(coordinator, "/logs/_settings").await;
    let uuid = settings["logs"]["settings"]["index"]["uuid"].as_str();
    let indices = cluster.nodes[replica].data_dir.join("indices");
    let shard = indices.join(uuid.expect("a uuid"));
    let (files, away) = (shard.join("tantivy"), shard.join("away"));

    std::fs::rename(&files, &away).expect("the files go away");
    write(&cluster, coordinator, (10, 15), "").await;
    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    let local = "/logs/_count?preference=_only_local";
    let missed = cluster.get(replica, local).await;
    assert_eq!(missed["count"], 10, "{missed}");

    std::fs::rename(&away, &files).expect("the files come back");
    cluster
        .wait(replica, local, |counted| counted["count"] == 15)
        .await;
}
