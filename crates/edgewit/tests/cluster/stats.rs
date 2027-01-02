//! Monitoring a cluster: `_cluster/stats` sums every node up, `_cat/allocation` has a row for each data node, and
//! `_cat/nodeattrs` one for each attribute of each node.

use http::{Method, StatusCode};
use serde_json::Value;

use super::{Cluster, REPLICATED};

/// `rows` without the row of `UNASSIGNED`, as `(node, column)`.
fn column<'a>(rows: &'a Value, name: &str) -> Vec<(&'a str, &'a str)> {
    let rows = rows.as_array().expect("rows").iter();
    let mut cells: Vec<_> = rows
        .map(|row| (row["node"].as_str().unwrap(), row[name].as_str().unwrap()))
        .collect();
    cells.sort_unstable();
    cells
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_is_counted_whichever_one_answers() {
    let cluster =
        Cluster::start_with(|_| vec![("node.attr.zone".to_owned(), "z1".to_owned())]).await;
    let at = cluster.node("c1");
    let (status, created) = cluster
        .call(at, Method::PUT, "/logs", Some(REPLICATED))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "green")
        .await;
    for id in 0..10 {
        let path = format!("/logs/_doc/{id}?refresh=true");
        let (status, answer) = cluster.call(at, Method::PUT, &path, Some("{}")).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    for at in [at, cluster.node("n1")] {
        let index = cluster.get(at, "/logs/_stats/docs").await;
        assert_eq!(index["_shards"]["total"], 6, "{index}");
        assert_eq!(index["_shards"]["successful"], 6, "{index}");
        for sums in [&index["_all"], &index["indices"]["logs"]] {
            assert_eq!(sums["primaries"]["docs"]["count"], 10, "{index}");
            assert_eq!(sums["total"]["docs"]["count"], 20, "{index}");
        }
        let nodes = cluster.get(at, "/_nodes/stats/indices/docs").await;
        let nodes = nodes["nodes"].as_object().expect("nodes").values();
        let docs = nodes.filter_map(|node| node["indices"]["docs"]["count"].as_u64());
        assert_eq!(docs.sum::<u64>(), 20);

        let summed = cluster.get(at, "/_cluster/stats").await;
        assert_eq!(summed["_nodes"]["successful"], 4, "{summed}");
        assert_eq!(summed["status"], "green", "{summed}");
        assert_eq!(summed["indices"]["count"], 1, "{summed}");
        assert_eq!(summed["indices"]["shards"]["total"], 6, "{summed}");
        assert_eq!(summed["indices"]["shards"]["primaries"], 3, "{summed}");
        assert_eq!(summed["indices"]["shards"]["replication"], 1.0, "{summed}");
        assert_eq!(summed["indices"]["docs"]["count"], 10, "{summed}");
        assert_eq!(summed["nodes"]["count"]["total"], 4, "{summed}");
        assert_eq!(summed["nodes"]["count"]["data"], 3, "{summed}");
        assert_eq!(summed["nodes"]["count"]["coordinating_only"], 1, "{summed}");

        let allocation = cluster.get(at, "/_cat/allocation?format=json").await;
        assert_eq!(
            column(&allocation, "shards"),
            [("n1", "2"), ("n2", "2"), ("n3", "2")]
        );
        for (node, bytes) in column(&allocation, "disk.indices") {
            assert_ne!(bytes, "0b", "{node}");
        }
        let one = cluster.get(at, "/_cat/allocation/n2?format=json").await;
        assert_eq!(column(&one, "shards"), [("n2", "2")]);

        let attributes = cluster.get(at, "/_cat/nodeattrs?format=json").await;
        assert_eq!(
            column(&attributes, "value"),
            [("c1", "z1"), ("n1", "z1"), ("n2", "z1"), ("n3", "z1")]
        );
    }
    let indices = cluster
        .get(at, "/_cat/indices/logs?format=json&bytes=b")
        .await;
    let size = |name: &str| -> u64 { indices[0][name].as_str().unwrap().parse().unwrap() };
    assert!(size("pri.store.size") > 0, "{indices}");
    assert!(size("store.size") > size("pri.store.size"), "{indices}");

    let one = cluster.get(at, "/_cluster/stats/nodes/n1").await;
    assert_eq!(one["_nodes"]["total"], 1, "{one}");
    assert_eq!(one["indices"]["shards"]["total"], 2, "{one}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_nodes_say_to_each_other_is_counted() {
    let cluster = Cluster::start().await;
    let at = cluster.node("n1");
    let (status, created) = cluster
        .call(at, Method::PUT, "/logs", Some(REPLICATED))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let health = "/_cluster/health";
    cluster
        .wait(at, health, |health| health["status"] == "green")
        .await;

    let path = "/_nodes/stats/transport,discovery";
    let shown = cluster.get(at, path).await;

    let nodes = shown["nodes"].as_object().expect("nodes").values();
    let number = |node: &Value, pointer: &str| {
        let number = node.pointer(pointer).and_then(Value::as_u64);
        number.unwrap_or_else(|| panic!("{pointer} in {node}"))
    };
    let mut made = 0;
    for node in nodes {
        for name in [
            "server_open",
            "total_outbound_connections",
            "rx_count",
            "rx_size_in_bytes",
            "tx_count",
            "tx_size_in_bytes",
        ] {
            assert!(
                number(node, &format!("/transport/{name}")) > 0,
                "{name} in {node}"
            );
        }
        let changes = "/discovery/published_cluster_states/compatible_diffs";
        assert!(number(node, changes) > 0, "{node}");
        made += number(node, "/discovery/cluster_state_stats/overall/update_count");
    }
    // Only the manager makes them.
    assert!(made > 0, "{shown}");
}
