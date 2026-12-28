//! Requests that ask every node about its part (ADR 0404): `_upgrade` and `_cat/pit_segments`; and a stream of bulk
//! requests, whose batches the node that reads it sends on.

use std::collections::BTreeSet;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// The nodes in the `id` column of `rows`, and how many documents their segments hold.
fn held(rows: &Value) -> (BTreeSet<&str>, u64) {
    let rows = rows.as_array().expect("rows");
    let documents = rows.iter().map(|row| {
        let count = row["docs.count"].as_str().expect("a count");
        count.parse::<u64>().expect("a number")
    });
    let nodes = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    (nodes, documents.sum())
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_tells_its_part() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let stream: String = (0..20)
        .map(|n| [r#"{"index":{}}"#, &json!({ "n": n }).to_string(), ""].join("\n"))
        .collect();
    let path = "/logs/_bulk/stream?refresh=true&batch_size=100";
    let (status, written) = cluster.call(at, Method::POST, path, Some(&stream)).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(
        written["items"].as_array().map(Vec::len),
        Some(20),
        "{written}"
    );

    let (status, upgraded) = cluster.call(at, Method::POST, "/logs/_upgrade", None).await;
    assert_eq!(status, StatusCode::OK, "{upgraded}");
    let shards = &upgraded["_shards"];
    assert_eq!(shards["successful"], shards["total"], "{upgraded}");
    let version = &upgraded["upgraded_indices"]["logs"]["upgrade_version"];
    assert_eq!(version, "3.10.1", "{upgraded}");

    let opened = "/logs/_search/point_in_time?keep_alive=5m";
    let (_, opened) = cluster.call(at, Method::POST, opened, None).await;
    let ids = json!({"pit_id": [opened["pit_id"]]}).to_string();
    let columns = "format=json&h=id,docs.count";
    for asked in 0..cluster.nodes.len() {
        let path = format!("/_cat/pit_segments?{columns}");
        let (status, rows) = cluster.call(asked, Method::GET, &path, Some(&ids)).await;
        assert_eq!(status, StatusCode::OK, "{rows}");
        let (nodes, documents) = held(&rows);
        assert_eq!(documents, 30, "{rows}");
        assert!(!nodes.is_empty(), "{rows}");
        let every = cluster
            .get(asked, &format!("/_cat/pit_segments/_all?{columns}"))
            .await;
        assert_eq!(held(&every), (nodes, documents));
    }
}
