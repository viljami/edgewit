//! A failover when the copies differ: the old primary's last write reached one replica and not the other, and the
//! other takes over. The new primary reuses that write's `_seq_no`, so the replica that holds it must be brought in
//! line before it counts again, or it would skip an acknowledged write.

use std::{path::Path, process::Command, time::Duration};

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Cluster, transport::post};

/// `logs` with one shard on every data node: a primary and two replicas.
pub(super) const DOCUMENTS: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"},
        "filler":{"type":"keyword","index":false,"doc_values":false}}}}"#;

/// The same, its replicas copying the primary's segments (ADR 0100).
const SEGMENTS: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "replication":{"type":"SEGMENT"},"unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"},
        "filler":{"type":"keyword","index":false,"doc_values":false}}}}"#;

/// The node names of the copies of `logs` of a `kind` (`p` or `r`), as node `at` sees them.
pub(super) async fn holders(cluster: &Cluster, at: usize, kind: &str) -> Vec<String> {
    let shards = cluster.get(at, "/_cat/shards/logs?format=json").await;
    shards
        .as_array()
        .expect("shards")
        .iter()
        .filter(|row| row["prirep"] == kind && row["state"] == "STARTED")
        .filter_map(|row| row["node"].as_str().map(str::to_owned))
        .collect()
}

/// `_recovery` of the copy of `logs` on node `name`: the operations and the bytes of a whole copy it took.
async fn recovered(cluster: &Cluster, at: usize, name: &str) -> (Value, Value) {
    let recovery = cluster.get(at, "/logs/_recovery").await;
    let copy = recovery["logs"]["shards"]
        .as_array()
        .expect("copies")
        .iter()
        .find(|copy| copy["target"]["name"] == name)
        .expect("a copy on the node");
    assert_eq!(copy["type"], "PEER", "{recovery}");
    (
        copy["translog"]["recovered"].clone(),
        copy["index"]["size"]["recovered_in_bytes"].clone(),
    )
}

/// The size of a document too large for the socket buffers between two nodes, so a node that does not read gets only
/// a part of it: more than the largest send buffer the kernel gives a TCP socket and the receive buffer of a
/// connection that has carried only small messages.
pub(super) fn too_large_to_buffer() -> usize {
    let send_buffer = std::fs::read_to_string("/proc/sys/net/ipv4/tcp_wmem")
        .ok()
        .and_then(|sizes| sizes.split_whitespace().last()?.parse::<usize>().ok())
        .unwrap_or(4 << 20);
    send_buffer + (2 << 20)
}

/// Stops (`STOP`) or continues (`CONT`) the process of node `at` without ending it.
pub(super) fn signal(cluster: &Cluster, at: usize, name: &str) {
    let pid = cluster.nodes[at]
        .child
        .as_ref()
        .and_then(tokio::process::Child::id)
        .expect("a running node");
    let sent = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .expect("run kill");
    assert!(sent.success(), "kill -{name} {pid}");
}

/// The bytes of the files under `dir`.
pub(super) fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// How many documents the copy of `logs` on node `at` finds, if the node answers.
pub(super) async fn searched(cluster: &Cluster, at: usize) -> Option<u64> {
    let path = "/logs/_count?preference=_only_local";
    let (_, counted) = cluster.try_call(at, Method::GET, path, None).await.ok()?;
    counted["count"].as_u64()
}

/// The ids of the documents tagged `late` that the copies `preference` names find.
async fn late(cluster: &Cluster, at: usize, preference: &str) -> Vec<u64> {
    let found = cluster
        .get(
            at,
            &format!("/logs/_search?preference={preference}&q=tag:late&size=100&_source=false"),
        )
        .await;
    assert_eq!(found["_shards"]["failed"], 0, "{found}");
    let mut ids: Vec<u64> = found["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["_id"].as_str()?.parse().ok())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::document_replication(DOCUMENTS)]
#[case::segment_replication(SEGMENTS)]
#[tokio::test(flavor = "multi_thread")]
async fn a_replica_that_missed_the_old_primarys_last_write_takes_over_without_losing_a_write(
    #[case] index: &str,
) {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(index).await;
    let primary = cluster.node(&holders(&cluster, coordinator, "p").await[0]);
    let others = holders(&cluster, coordinator, "r").await;
    // The in-sync replica with the lowest node id takes over: it is the one that misses the write.
    let nodes = cluster.get(coordinator, "/_nodes").await;
    let mut replicas: Vec<(String, String)> = nodes["nodes"]
        .as_object()
        .expect("nodes")
        .iter()
        .filter_map(|(id, node)| Some((id.clone(), node["name"].as_str()?.to_owned())))
        .filter(|(_, name)| others.contains(name))
        .collect();
    replicas.sort();
    assert_eq!(replicas.len(), 2, "{others:?}");
    let (behind, ahead) = (cluster.node(&replicas[0].1), cluster.node(&replicas[1].1));

    // The replica that will take over stops reading once the primary has the write in its WAL, so the write reaches
    // only the other one.
    let large = too_large_to_buffer();
    let grown = |at: usize, from: u64| size(&cluster.nodes[at].data_dir) >= from + large as u64;
    let before = [primary, ahead].map(|at| size(&cluster.nodes[at].data_dir));
    let (client, address) = (
        cluster.client.clone(),
        cluster.nodes[primary].http.to_string(),
    );
    let unacknowledged = tokio::spawn(async move {
        let body = json!({"n": 0, "tag": "old", "filler": "x".repeat(large)}).to_string();
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        );
        let path = "/logs/_doc/unacknowledged";
        let _ = client
            .send(
                &address,
                Method::PUT,
                path,
                &headers,
                body.into(),
                super::SETTLE,
            )
            .await;
    });
    let deadline = tokio::time::Instant::now() + super::SETTLE;
    while !grown(primary, before[0]) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the primary never wrote"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    signal(&cluster, behind, "STOP");
    // Stopped for less than the cluster takes to count a node as gone.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    // It is there once its WAL holds it, or, when the copy got it in a segment of its primary instead, once its
    // searches find it.
    while !grown(ahead, before[1]) && searched(&cluster, ahead).await != Some(11) {
        if tokio::time::Instant::now() >= deadline {
            signal(&cluster, behind, "CONT");
            panic!("the write never reached the other replica");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cluster.stop(primary).await;
    signal(&cluster, behind, "CONT");
    unacknowledged.await.expect("the write's task");

    cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            rows.as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["prirep"] == "p"
                        && row["state"] == "STARTED"
                        && row["node"] == cluster.nodes[behind].name.as_str()
                })
            })
        })
        .await;
    // The new primary never got the old one's last write.
    let (status, missed) = cluster
        .call(coordinator, Method::GET, "/logs/_doc/unacknowledged", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missed}");
    let mut acknowledged = Vec::new();
    for n in 100..130_u64 {
        let (status, written) = cluster
            .call(
                coordinator,
                Method::PUT,
                &format!("/logs/_doc/{n}"),
                Some(&json!({"n": n, "tag": "late"}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
        acknowledged.push(n);
    }

    // Both copies left are in sync again and hold every acknowledged write.
    cluster
        .wait(coordinator, "/_cat/shards/logs?format=json", |rows| {
            let started =
                |rows: &Vec<Value>| rows.iter().filter(|row| row["state"] == "STARTED").count();
            rows.as_array().is_some_and(|rows| started(rows) == 2)
        })
        .await;
    // The one that holds the write was taken back, not copied whole. With segment replication that depends on whether
    // the write came as a record before the primary stopped, or only in a segment, which does not say what was
    // deleted: then it is copied whole. Either way it must hold the right documents below.
    if index == DOCUMENTS {
        let name = cluster.nodes[ahead].name.clone();
        let (_, bytes) = recovered(&cluster, coordinator, &name).await;
        assert_eq!(bytes, 0);
    }
    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    assert_eq!(late(&cluster, coordinator, "_primary").await, acknowledged);
    assert_eq!(late(&cluster, coordinator, "_replica").await, acknowledged);
    // The write nobody was told is there is gone from both.
    for node in [behind, ahead] {
        assert_eq!(searched(&cluster, node).await, Some(40), "on node {node}");
    }
}

/// 12 MB of documents on three copies; the primary's node leaves and comes back.
#[rstest]
#[case::document_replication("DOCUMENT")]
#[case::segment_replication("SEGMENT")]
#[tokio::test(flavor = "multi_thread")]
async fn after_a_failover_the_other_copies_get_only_the_writes_they_lack(#[case] kind: &str) {
    let mut cluster = Cluster::start().await;
    let index = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 2, "replication": {"type": kind}},
        "mappings": {"properties": {"n": {"type": "long"}, "tag": {"type": "keyword"},
            "filler": {"type": "keyword", "index": false, "doc_values": false}}}
    });
    let coordinator = cluster.logs(&index.to_string()).await;
    let filler = "x".repeat(100 << 10);
    let lines: String = (10..130)
        .flat_map(|n: u64| {
            [
                json!({"index": {"_index": "logs", "_id": n.to_string()}}),
                json!({"n": n, "filler": filler}),
            ]
        })
        .flat_map(|line| [line.to_string(), "\n".to_owned()])
        .collect();
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&lines),
        )
        .await;
    assert_eq!((status, &bulk["errors"]), (StatusCode::OK, &json!(false)));

    let old = cluster.node(&holders(&cluster, coordinator, "p").await[0]);
    let old_name = cluster.nodes[old].name.clone();
    cluster.stop(old).await;
    let started = |rows: &Value| {
        rows.as_array().map_or(0, |rows| {
            rows.iter()
                .filter(|row| row["state"] == "STARTED" && row["node"] != old_name.as_str())
                .count()
        })
    };
    let promoted = |rows: &Value| {
        rows.as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["prirep"] == "p" && row["node"] != old_name.as_str())
        })
    };
    let shards = "/_cat/shards/logs?format=json";
    // The other replica counts as in sync with the new primary again, and got nothing for it.
    cluster
        .wait(coordinator, shards, |rows| {
            promoted(rows) && started(rows) == 2
        })
        .await;
    let other = holders(&cluster, coordinator, "r").await.remove(0);
    let took = recovered(&cluster, coordinator, &other).await;
    assert_eq!(took, (json!(0), json!(0)));

    // The old primary misses 20 writes and a delete, and gets those when it is back.
    let mut acknowledged = Vec::new();
    for n in 200..220_u64 {
        let document = json!({"n": n, "tag": "late"}).to_string();
        let path = format!("/logs/_doc/{n}");
        let (status, written) = cluster
            .call(coordinator, Method::PUT, &path, Some(&document))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
        acknowledged.push(n);
    }
    let (status, deleted) = cluster
        .call(coordinator, Method::DELETE, "/logs/_doc/10", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    cluster.restart(old);
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    let took = recovered(&cluster, coordinator, &old_name).await;
    assert_eq!(took, (json!(21), json!(0)));

    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    for node in 0..3 {
        assert_eq!(late(&cluster, node, "_only_local").await, acknowledged);
        assert_eq!(searched(&cluster, node).await, Some(149), "on node {node}");
    }
}

/// The node of the replica of shard 0 of `logs`, and a message to it without records from the shard's primary.
pub async fn message_to_replica(cluster: &Cluster, coordinator: usize) -> (usize, Value) {
    let primary = holders(cluster, coordinator, "p").await.remove(0);
    let replica = cluster.node(&holders(cluster, coordinator, "r").await[0]);
    let nodes = cluster.get(coordinator, "/_nodes").await;
    let primary_id = nodes["nodes"]
        .as_object()
        .expect("nodes")
        .iter()
        .find(|(_, node)| node["name"] == primary.as_str())
        .map(|(id, _)| id)
        .expect("the primary's node");
    let index = cluster
        .get(coordinator, "/_cat/indices/logs?format=json")
        .await;
    let message = json!({"uuid": index[0]["uuid"], "shard": 0, "term": 1, "primary": primary_id,
        "state_version": 0, "records": [], "next_seq_no": 0});
    (replica, message)
}

/// The first part of a whole copy that was sent for an earlier repair and arrives once the replica is in sync.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_part_of_a_repair_does_not_replace_a_copy_in_sync() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(DOCUMENTS).await;
    let (replica, part) = message_to_replica(&cluster, coordinator).await;

    let (status, text) = post(&cluster, replica, "/_cluster_internal/recover", None, &part).await;

    assert_eq!(
        (status, text.as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "the replica here is in sync"
        )
    );
    assert_eq!(searched(&cluster, replica).await, Some(10));
}
