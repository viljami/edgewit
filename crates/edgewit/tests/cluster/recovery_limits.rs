//! Copies of large shards: writes go on meanwhile, and only so many are made at once (ADR 0468).

use std::fmt::Write;

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

/// More than one part of a copy, which has 8 MB, also on disk, where `noise` takes half as much.
const DOCS: u64 = 1_100;

/// Twenty thousand signs that take ten thousand bytes compressed, others for each `n`.
fn noise(n: u64) -> String {
    let mut state = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut text = String::with_capacity(20_000);
    while text.len() < 20_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        write!(text, "{state:016x}").expect("a text");
    }
    text
}

async fn set(cluster: &Cluster, settings: &Value) {
    let body = json!({"persistent": settings}).to_string();
    let answer = cluster.call(0, Method::PUT, "/_cluster/settings", Some(&body));
    let (status, body) = answer.await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A cluster with the index `big`, of one shard without a replica.
async fn with_a_large_shard(settings: &Value) -> Cluster {
    let cluster = Cluster::start().await;
    set(&cluster, settings).await;
    let index = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"noise": {"type": "keyword", "index": false, "doc_values": false}}},
    });
    let index = index.to_string();
    let (status, body) = cluster.call(0, Method::PUT, "/big", Some(&index)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for from in (0..DOCS).step_by(275) {
        let mut lines = String::new();
        for n in from..from + 275 {
            let doc = json!({"n": n, "noise": noise(n)});
            writeln!(lines, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{doc}").expect("a line");
        }
        let (status, body) = cluster
            .call(0, Method::POST, "/big/_bulk", Some(&lines))
            .await;
        assert_eq!((status, &body["errors"]), (StatusCode::OK, &json!(false)));
    }
    cluster
}

async fn ask_for_a_replica(cluster: &Cluster) {
    let body = json!({"number_of_replicas": 1}).to_string();
    let (status, body) = cluster
        .call(0, Method::PUT, "/big/_settings", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn status_of(cluster: &Cluster) -> Value {
    cluster.get(0, "/_cluster/health/big").await["status"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_go_on_while_a_large_shard_is_copied() {
    let cluster = with_a_large_shard(&json!({"indices.recovery.max_bytes_per_sec": "6mb"})).await;
    ask_for_a_replica(&cluster).await;
    let mut written = 0;
    while status_of(&cluster).await != "green" {
        // Changes, deletes and new documents, all of which the replica gets after the copy began.
        let changed = json!({"n": -1, "round": written}).to_string();
        let new = format!("/big/_doc/new{written}");
        for (method, path, body) in [
            (Method::PUT, "/big/_doc/1", Some(changed.as_str())),
            (Method::PUT, new.as_str(), Some("{\"n\":-2}")),
            (
                Method::DELETE,
                &format!("/big/_doc/{}", 100 + written),
                None,
            ),
        ] {
            let (status, body) = cluster.call(0, method, path, body).await;
            assert!(status.is_success(), "{path}: {body}");
        }
        written += 1;
        assert!(written < 500, "the copy does not end");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // Three seconds and more of copying: writes that waited for it would have come through once or twice.
    assert!(written > 10, "{written} rounds of writes");

    let (status, body) = cluster.call(0, Method::POST, "/big/_refresh", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let expected = DOCS; // As many were deleted as came.
    for copy in ["_primary", "_replica"] {
        let count = |query: &str| format!("/big/_search?size=0&preference={copy}&q={query}");
        for (query, expected) in [
            ("*:*", expected),
            ("n:%5C-2", written),
            (&format!("round:{}", written - 1), 1),
        ] {
            let found = cluster.get(0, &count(query)).await;
            assert_eq!(found["hits"]["total"]["value"], expected, "{copy} {query}");
        }
    }
}

#[rstest]
#[case::sent("cluster.routing.allocation.node_concurrent_outgoing_recoveries")]
#[case::taken("cluster.routing.allocation.node_concurrent_incoming_recoveries")]
#[case::both("cluster.routing.allocation.node_concurrent_recoveries")]
#[tokio::test(flavor = "multi_thread")]
async fn a_large_shard_waits_for_a_place(#[case] setting: &str) {
    let cluster = with_a_large_shard(&json!({setting: 0})).await;
    ask_for_a_replica(&cluster).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(status_of(&cluster).await, "yellow");
    set(&cluster, &json!({setting: null})).await;
    let green = |health: &Value| health["status"] == "green";
    cluster.wait(0, "/_cluster/health/big", green).await;
}
