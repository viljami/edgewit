//! What the nodes of a cluster count of neural search and of learning to rank (ADR 0372): whichever is asked, all answer.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const STATS: &str = "/_plugins/_neural/stats";

fn ids(shown: &Value) -> Vec<String> {
    let nodes = shown["nodes"].as_object().expect("nodes");
    nodes.keys().cloned().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_counts_what_it_was_asked() {
    let cluster = Cluster::start().await;
    let all = cluster.nodes.len();
    let settings = json!({"persistent": {"plugins.neural_search.stats_enabled": true}}).to_string();
    let index = json!({"mappings": {"properties": {"s": {"type": "rank_features"}}}}).to_string();
    for (method, path, body) in [
        (Method::PUT, "/_cluster/settings", settings),
        (Method::PUT, "/things", index),
    ] {
        let (status, answer) = cluster.call(0, method, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let search =
        json!({"query": {"neural_sparse": {"s": {"query_tokens": {"a": 1.0}}}}}).to_string();
    for at in 0..all {
        cluster
            .wait(at, &format!("{STATS}?timeout=5s"), |shown| {
                shown["_nodes"]["total"] == all
            })
            .await;
        let path = "/things/_search";
        let (status, answer) = cluster.call(at, Method::POST, path, Some(&search)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let count = "/query/neural_sparse/neural_sparse_query_requests";
    for at in 0..all {
        let path = format!("{STATS}/neural_sparse_query_requests,cluster_version");
        let shown = cluster.get(at, &path).await;
        assert_eq!(shown["_nodes"]["successful"], all, "{shown}");
        assert_eq!(shown["info"], json!({"cluster_version": "3.10.1"}));
        assert_eq!(shown["all_nodes"].pointer(count), Some(&json!(all)));
        let nodes = ids(&shown);
        assert_eq!(nodes.len(), all, "{shown}");
        for node in shown["nodes"].as_object().expect("nodes").values() {
            assert_eq!(node.pointer(count), Some(&json!(1)), "{shown}");
        }

        // Only an id names a node, and names that there are not are refused with the path that was asked.
        let one = format!("/_plugins/_neural/{}/stats?pretty", nodes[0]);
        assert_eq!(ids(&cluster.get(at, &one).await), [nodes[0].as_str()]);
        let every = cluster.get(at, "/_plugins/_neural/nope/stats").await;
        assert_eq!(ids(&every), nodes);
        let (status, refused) = cluster
            .call(at, Method::GET, &format!("{STATS}/nope"), None)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            refused["error"]["reason"],
            "request [/_plugins/_neural/stats/nope] contains unrecognized stat: [nope]"
        );

        let shown = cluster.get(at, "/_plugins/_ltr/stats").await;
        assert_eq!(
            (ids(&shown), &shown["status"]),
            (nodes.clone(), &json!("green")),
            "{shown}"
        );
        assert_eq!(
            shown["_nodes"],
            json!({"total": all, "successful": all, "failed": 0})
        );
        let one = format!("/_plugins/_ltr/{}/stats/cache", nodes[0]);
        assert_eq!(ids(&cluster.get(at, &one).await), [nodes[0].as_str()]);
    }
}
