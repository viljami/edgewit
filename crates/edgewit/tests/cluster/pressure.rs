//! `indexing_pressure.memory.limit` in a cluster (ADR 0131): the node that holds a shard's primary refuses the writes
//! that other nodes send it past its limit, item by item, and Edgewit's own writes wait for it instead.

use std::{net::SocketAddr, time::Duration};

use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, net::TcpStream};

use super::{Cluster, LOGS, ten_documents};

const LIMIT: usize = 1 << 20;
const TYPE: &str = "rejected_execution_exception";

async fn start() -> Cluster {
    Cluster::start_with(|_| {
        vec![(
            "indexing_pressure.memory.limit".to_owned(),
            format!("{LIMIT}b"),
        )]
    })
    .await
}

/// The node that holds shard 0 of `index`.
async fn holder(cluster: &Cluster, index: &str) -> usize {
    let rows = cluster
        .get(0, &format!("/_cat/shards/{index}?format=json"))
        .await;
    let row = rows
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["shard"] == "0"));
    cluster.node(row.expect("shard 0")["node"].as_str().expect("its node"))
}

/// A write that keeps the node at `http` one byte below its limit, until it is dropped.
async fn fill(cluster: &Cluster, at: usize) -> TcpStream {
    let http: SocketAddr = cluster.nodes[at].http;
    let mut busy = TcpStream::connect(http).await.expect("connect");
    let head = format!(
        "POST /logs/_bulk HTTP/1.1\r\nhost: {http}\r\ncontent-type: application/x-ndjson\r\ncontent-length: {}\r\n\r\n",
        LIMIT - 1
    );
    busy.write_all(head.as_bytes()).await.expect("send");
    let expected = json!(LIMIT - 1);
    cluster
        .wait(at, "/_nodes/_local/stats/indexing_pressure", |stats| {
            memory(stats)["current"]["coordinating_in_bytes"] == expected
        })
        .await;
    busy
}

fn memory(stats: &Value) -> &Value {
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    &node.expect("a node")["indexing_pressure"]["memory"]
}

fn result(item: &Value) -> &Value {
    &item["index"]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_primary_refuses_its_items_and_the_others_are_written() {
    let cluster = start().await;
    let at = cluster.node("c1");
    cluster.call(at, Method::PUT, "/logs", Some(LOGS)).await;
    cluster
        .get(at, "/_cluster/health?wait_for_status=green&timeout=30s")
        .await;
    // `logs` has one shard on each data node.
    let full = holder(&cluster, "logs").await;

    let busy = fill(&cluster, full).await;
    let (status, answer) = cluster
        .call(at, Method::POST, "/_bulk", Some(&ten_documents()))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["errors"], true, "{answer}");
    let items = answer["items"].as_array().expect("items");
    assert_eq!(items.len(), 10);
    let refused: Vec<&Value> = items
        .iter()
        .map(result)
        .filter(|item| item["status"] == 429)
        .collect();
    assert!(!refused.is_empty() && refused.len() < 10, "{answer}");
    for (n, item) in items.iter().map(result).enumerate() {
        assert_eq!(item["_index"], "logs");
        assert_eq!(item["_id"], n.to_string());
        if item["status"] != 429 {
            assert_eq!(item["status"], 201, "{item}");
            continue;
        }
        assert_eq!(item["error"]["type"], TYPE);
        let reason = item["error"]["reason"].as_str().expect("a reason");
        let (held, limit) = (LIMIT - 1, LIMIT);
        assert!(
            reason.starts_with(&format!(
                "rejected execution of primary operation [coordinating_and_primary_bytes={held}, replica_bytes=0, \
                 all_bytes={held}, primary_operation_bytes="
            )) && reason.ends_with(&format!(", max_coordinating_and_primary_bytes={limit}]")),
            "{reason}"
        );
    }

    let id = refused[0]["_id"].as_str().expect("an id");
    let path = format!("/logs/_doc/{id}?refresh=true");
    let (status, answer) = cluster
        .call(at, Method::PUT, &path, Some(r#"{"n":1}"#))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{answer}");
    assert_eq!(answer["error"]["type"], TYPE);
    let answer = cluster
        .get(full, "/_nodes/_local/stats/indexing_pressure")
        .await;
    assert_eq!(
        memory(&answer)["total"]["primary_rejections"],
        2,
        "{answer}"
    );

    drop(busy);
    cluster
        .wait(full, "/_nodes/_local/stats/indexing_pressure", |stats| {
            memory(stats)["current"]["all_in_bytes"] == 0
        })
        .await;
    let (status, answer) = cluster
        .call(at, Method::PUT, &path, Some(r#"{"n":1}"#))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let answer = cluster
        .get(full, "/_nodes/_local/stats/indexing_pressure")
        .await;
    assert!(
        memory(&answer)["total"]["primary_in_bytes"].as_u64() > Some(0),
        "{answer}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reindex_waits_for_a_full_primary() {
    let cluster = start().await;
    let at = cluster.logs(LOGS).await;
    // One shard, so the documents of the other two nodes go to its node.
    let one = r#"{"settings":{"number_of_shards":1,"number_of_replicas":0}}"#;
    cluster.call(at, Method::PUT, "/copy", Some(one)).await;
    cluster
        .get(at, "/_cluster/health?wait_for_status=green&timeout=30s")
        .await;
    let full = holder(&cluster, "copy").await;

    let busy = fill(&cluster, full).await;
    let reindex = r#"{"source":{"index":"logs"},"dest":{"index":"copy"}}"#;
    let copied = cluster.call(at, Method::POST, "/_reindex?refresh=true", Some(reindex));
    let release = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        drop(busy);
    };
    let ((status, answer), ()) = tokio::join!(copied, release);
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["failures"], json!([]), "{answer}");
    assert_eq!(answer["created"], 10, "{answer}");
    let count = cluster.get(at, "/copy/_count").await;
    assert_eq!(count["count"], 10);
}
