//! A primary that is killed after it wrote a document down and before its replica had it, and that is back before the
//! cluster counts its node as gone: it is still the primary, and nobody writes to the shard again. Its replica must
//! get the document all the same, or a search answers differently by copy (ADR 0194).

use std::time::Duration;

use http::Method;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Cluster,
    failover::{holders, searched, signal, size, too_large_to_buffer},
};

/// `logs` with one shard and one replica, which is not made elsewhere while its node is away.
fn index(replication: &str) -> String {
    let settings = json!({
        "number_of_shards": 1, "number_of_replicas": 1, "replication": {"type": replication},
        "unassigned": {"node_left": {"delayed_timeout": "10m"}}
    });
    let filler = json!({"type": "keyword", "index": false, "doc_values": false});
    let properties = json!({"n": {"type": "long"}, "tag": {"type": "keyword"}, "filler": filler});
    json!({"settings": settings, "mappings": {"properties": properties}}).to_string()
}

#[rstest]
#[case::document_replication("DOCUMENT")]
#[case::segment_replication("SEGMENT")]
#[tokio::test(flavor = "multi_thread")]
async fn the_replica_gets_what_the_primary_wrote_down_before_it_was_killed(#[case] kind: &str) {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(&index(kind)).await;
    let primary = cluster.node(&holders(&cluster, coordinator, "p").await[0]);
    let replica = cluster.node(&holders(&cluster, coordinator, "r").await[0]);
    // The replica reads nothing, so it gets only the part of the document that fits the buffers.
    let large = too_large_to_buffer();
    let before = size(&cluster.nodes[primary].data_dir);
    let (client, address) = (
        cluster.client.clone(),
        cluster.nodes[primary].http.to_string(),
    );
    signal(&cluster, replica, "STOP");
    let unacknowledged = tokio::spawn(async move {
        let body = json!({"n": 0, "filler": "x".repeat(large)}).to_string();
        let mut headers = http::HeaderMap::new();
        let json = http::HeaderValue::from_static("application/json");
        headers.insert(http::header::CONTENT_TYPE, json);
        let path = "/logs/_doc/unacknowledged";
        let sent = client.send(
            &address,
            Method::PUT,
            path,
            &headers,
            body.into(),
            super::SETTLE,
        );
        sent.await.is_ok()
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while size(&cluster.nodes[primary].data_dir) < before + large as u64 {
        if tokio::time::Instant::now() >= deadline {
            signal(&cluster, replica, "CONT");
            panic!("the primary never wrote");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cluster.stop(primary).await;
    cluster.restart(primary);
    signal(&cluster, replica, "CONT");
    assert!(!unacknowledged.await.expect("the write's task"));

    let green = |health: &Value| health["status"] == "green" && health["number_of_nodes"] == 4;
    let deadline = tokio::time::Instant::now() + super::SETTLE;
    loop {
        cluster.wait(coordinator, "/_cluster/health", green).await;
        cluster
            .call(coordinator, Method::POST, "/logs/_refresh", None)
            .await;
        let mut found = Vec::new();
        for node in [primary, replica] {
            found.push(searched(&cluster, node).await);
        }
        if found == [Some(11), Some(11)] {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the primary finds {:?}, its replica {:?}",
            found[0],
            found[1]
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
