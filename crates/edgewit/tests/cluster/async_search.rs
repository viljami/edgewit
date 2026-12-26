//! Asynchronous searches in a cluster (ADR 0320): the node that a client sends one to keeps it, and every node finds it
//! by its id. The coordinating node `c1` holds no shards of `logs`.

use http::{Method, StatusCode};
use serde_json::Value;

use super::{Cluster, LOGS};

const API: &str = "/_plugins/_asynchronous_search";

/// Submits a search of `logs` on node `at`: the path of its result, once that is kept.
async fn kept(cluster: &Cluster, at: usize) -> String {
    let (status, answer) = cluster
        .call(
            at,
            Method::POST,
            &format!("/logs{API}?keep_on_completion=true&wait_for_completion_timeout=30s"),
            Some(r#"{"size":3,"sort":["n"]}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["response"]["hits"]["total"]["value"], 10, "{answer}");
    let path = format!("{API}/{}", answer["id"].as_str().expect("an id"));
    cluster
        .wait(at, &path, |search| search["state"] == "STORE_RESIDENT")
        .await;
    path
}

/// `counter` of each node, summed over the nodes that `path` answers for, and how many those are.
async fn counted(cluster: &Cluster, path: &str, counter: &str) -> (u64, usize) {
    let stats: Value = cluster.get(cluster.node("n1"), path).await;
    let nodes = stats["nodes"].as_object().expect("nodes");
    let counts = nodes
        .values()
        .map(|node| node["asynchronous_search_stats"][counter].as_u64());
    (
        counts.map(|count| count.expect("a count")).sum(),
        nodes.len(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_finds_a_search_until_its_node_leaves() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let first = kept(&cluster, coordinator).await;
    let second = kept(&cluster, coordinator).await;

    for name in ["n1", "n2", "n3"] {
        let read = cluster
            .get(
                cluster.node(name),
                &format!("{first}?wait_for_completion_timeout=1s"),
            )
            .await;
        assert_eq!(read["state"], "STORE_RESIDENT", "{read}");
        assert_eq!(read["response"]["hits"]["hits"][2]["_id"], "2", "{read}");
    }
    let everywhere = format!("{API}/stats");
    assert_eq!(counted(&cluster, &everywhere, "persisted").await, (2, 4));
    let one = format!("{API}/_nodes/c1/stats");
    assert_eq!(counted(&cluster, &one, "persisted").await, (2, 1));
    let none = format!("{API}/_nodes/nope/stats");
    assert_eq!(counted(&cluster, &none, "persisted").await, (0, 0));

    let other = cluster.node("n2");
    let (status, deleted) = cluster.call(other, Method::DELETE, &first, None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    let (status, _) = cluster.call(coordinator, Method::GET, &first, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    cluster.stop(coordinator).await;
    let other = cluster.node("n2");
    cluster.wait_for_nodes(other, 3).await;
    let (status, gone) = cluster.call(other, Method::GET, &second, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    assert_eq!(gone["error"]["type"], "resource_not_found_exception");
}
