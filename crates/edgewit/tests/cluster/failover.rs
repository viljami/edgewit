//! A failover when the copies differ: the old primary's last write reached one replica and not the other, and the
//! other takes over. The new primary reuses that write's `_seq_no`, so the replica that holds it must be brought in
//! line before it counts again, or it would skip an acknowledged write.

use std::{path::Path, process::Command, time::Duration};

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

/// `logs` with one shard on every data node: a primary and two replicas.
pub(super) const DOCUMENTS: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"},
        "filler":{"type":"keyword","index":false}}}}"#;

/// The same, its replicas copying the primary's segments (ADR 0100).
const SEGMENTS: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "replication":{"type":"SEGMENT"},"unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"},
        "filler":{"type":"keyword","index":false}}}}"#;

/// The size of a document too large for the socket buffers between two nodes, so a node that does not read gets only
/// a part of it: more than the largest send buffer the kernel gives a TCP socket and the receive buffer of a
/// connection that has carried only small messages.
fn too_large_to_buffer() -> usize {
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
fn size(dir: &Path) -> u64 {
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
async fn searched(cluster: &Cluster, at: usize) -> Option<u64> {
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
    let shards = cluster
        .get(coordinator, "/_cat/shards/logs?format=json")
        .await;
    let holders = |kind: &str| -> Vec<String> {
        shards
            .as_array()
            .expect("shards")
            .iter()
            .filter(|row| row["prirep"] == kind)
            .filter_map(|row| row["node"].as_str().map(str::to_owned))
            .collect()
    };
    let primary = cluster.node(&holders("p")[0]);
    // The in-sync replica with the lowest node id takes over: it is the one that misses the write.
    let nodes = cluster.get(coordinator, "/_nodes").await;
    let mut replicas: Vec<(String, String)> = nodes["nodes"]
        .as_object()
        .expect("nodes")
        .iter()
        .filter_map(|(id, node)| Some((id.clone(), node["name"].as_str()?.to_owned())))
        .filter(|(_, name)| holders("r").contains(name))
        .collect();
    replicas.sort();
    assert_eq!(replicas.len(), 2, "{shards}");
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
    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    assert_eq!(late(&cluster, coordinator, "_primary").await, acknowledged);
    assert_eq!(late(&cluster, coordinator, "_replica").await, acknowledged);
}
