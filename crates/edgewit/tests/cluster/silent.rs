//! Nodes that go silent instead of refusing connections, as when their network is gone (issue 303): a stopped process
//! keeps its connections open and answers nothing.

use std::time::{Duration, Instant};

use futures_util::future::join_all;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{
    Cluster, SETTLE,
    failover::{DOCUMENTS, signal},
};

/// Longer than a node may be silent before the cluster counts it as gone (5 s), and well below the 30 s after which
/// a request between nodes is given up on.
const SOON: Duration = Duration::from_secs(15);

/// The node with the primary of `logs`, then those with its replicas.
async fn holders(cluster: &Cluster) -> (usize, Vec<usize>) {
    let path = "/_cat/shards/logs?format=json";
    let shards = cluster.get(cluster.node("c1"), path).await;
    let on = |kind: &str| -> Vec<usize> {
        let rows = shards.as_array().expect("shards").iter();
        rows.filter(|row| row["prirep"] == kind)
            .filter_map(|row| Some(cluster.node(row["node"].as_str()?)))
            .collect()
    };
    (on("p")[0], on("r"))
}

async fn timed<T>(answer: impl Future<Output = T>) -> (T, Duration) {
    let sent = Instant::now();
    let answer = answer.await;
    (answer, sent.elapsed())
}

/// Writes document `id` through node `at`.
async fn write(cluster: &Cluster, at: usize, id: &str) -> (StatusCode, Value) {
    let path = format!("/logs/_doc/{id}");
    let body = json!({"n": 1}).to_string();
    cluster.call(at, Method::PUT, &path, Some(&body)).await
}

/// Waits until every copy of `logs`, on the nodes `primary` and `replicas`, holds the same number of documents.
async fn same_on_every_copy(cluster: &Cluster, primary: usize, replicas: &[usize]) {
    let green = |health: &Value| health["status"] == "green" && health["number_of_nodes"] == 4;
    let deadline = Instant::now() + SETTLE;
    loop {
        cluster.wait(primary, "/_cluster/health", green).await;
        cluster
            .call(primary, Method::POST, "/logs/_refresh", None)
            .await;
        let mut counts = Vec::new();
        for at in replicas.iter().chain([&primary]) {
            let path = "/logs/_count?preference=_only_local";
            counts.push(cluster.get(*at, path).await["count"].as_u64());
        }
        // The documents of `DOCUMENTS` and the write after the cluster healed.
        if counts.iter().all(|count| *count == counts[0]) && counts[0] >= Some(11) {
            return;
        }
        assert!(Instant::now() < deadline, "the copies differ: {counts:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_replica_holds_up_requests_only_until_it_counts_as_gone() {
    let cluster = Cluster::start().await;
    cluster.logs(DOCUMENTS).await;
    let (primary, replicas) = holders(&cluster).await;

    signal(&cluster, replicas[0], "STOP");
    let search = cluster.call(primary, Method::GET, "/logs/_search", None);
    let shards = cluster.call(primary, Method::GET, "/_cat/shards?format=json", None);
    let (written, searched, listed) = tokio::join!(
        timed(write(&cluster, primary, "late")),
        timed(search),
        timed(shards)
    );
    signal(&cluster, replicas[0], "CONT");

    let ((status, body), took) = written;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(took < SOON, "the write took {took:?}");
    assert!(searched.1 < SOON, "the search took {:?}", searched.1);
    assert!(listed.1 < SOON, "_cat/shards took {:?}", listed.1);
    let green = |health: &Value| health["status"] == "green" && health["number_of_nodes"] == 4;
    cluster.wait(primary, "/_cluster/health", green).await;
    cluster
        .call(primary, Method::POST, "/logs/_refresh", None)
        .await;
    for at in [primary, replicas[0], replicas[1]] {
        let path = "/logs/_count?preference=_only_local";
        assert_eq!(cluster.get(at, path).await["count"], 11);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_primary_cut_off_from_the_cluster_refuses_writes_soon() {
    let cluster = Cluster::start().await;
    cluster.logs(DOCUMENTS).await;
    let (primary, replicas) = holders(&cluster).await;

    for at in &replicas {
        signal(&cluster, *at, "STOP");
    }
    let ids: Vec<String> = (0..6).map(|n| format!("cut-off-{n}")).collect();
    let writes = ids.iter().map(|id| write(&cluster, primary, id));
    let (answers, took) = timed(join_all(writes)).await;
    for at in &replicas {
        signal(&cluster, *at, "CONT");
    }

    for (status, body) in &answers {
        assert_eq!(*status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    }
    assert!(took < SOON, "the writes took {took:?}");
    // While the cluster elects a manager again, writes may still be refused.
    let deadline = Instant::now() + SETTLE;
    loop {
        let (status, body) = write(&cluster, primary, "after").await;
        // 200 when the primary kept an earlier try that it had refused for want of a replica.
        if status.is_success() {
            break;
        }
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(Instant::now() < deadline, "still refused: {body}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The refused writes are on the old primary alone until the copies are brought in line.
    same_on_every_copy(&cluster, primary, &replicas).await;
}
