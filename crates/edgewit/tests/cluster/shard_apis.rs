//! The APIs that show each shard copy, asked on the coordinating node `c1`, which holds none.

use std::collections::BTreeSet;

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::Value;

use super::{Cluster, REPLICATED};

/// The nodes of `copies`, as `node` reads them.
fn holders<'a>(copies: &'a Value, node: impl Fn(&'a Value) -> &'a str) -> BTreeSet<&'a str> {
    copies
        .as_array()
        .expect("copies")
        .iter()
        .map(node)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn segments_lists_those_of_every_copy() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let answer = cluster.get(at, "/logs/_segments").await;

    assert_eq!(answer["_shards"]["total"], 6, "{answer}");
    assert_eq!(answer["_shards"]["successful"], 6, "{answer}");
    let shards = &answer["indices"]["logs"]["shards"];
    let mut docs = [0, 0];
    for shard in ["0", "1", "2"] {
        let copies = &shards[shard];
        let nodes = holders(copies, |copy| {
            copy["routing"]["node"].as_str().expect("a node")
        });
        assert_eq!(nodes.len(), 2, "{copies}");
        for copy in copies.as_array().expect("copies") {
            let primary = copy["routing"]["primary"].as_bool().expect("a flag");
            let segments = copy["segments"].as_object().expect("segments").values();
            let held = segments.map(|segment| segment["num_docs"].as_u64().expect("a count"));
            docs[usize::from(primary)] += held.sum::<u64>();
        }
    }
    assert_eq!(docs, [10, 10], "{answer}");
}

#[rstest]
#[case::any("", 2)]
#[case::primary("?preference=_primary", 1)]
#[case::replica("?preference=_replica", 1)]
#[case::a_node_first("?preference=_prefer_nodes:n1", 2)]
#[tokio::test(flavor = "multi_thread")]
async fn search_shards_shows_the_copies_a_search_may_read(
    #[case] preference: &str,
    #[case] copies: usize,
) {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let answer = cluster
        .get(at, &format!("/logs/_search_shards{preference}"))
        .await;

    let groups = answer["shards"].as_array().expect("groups");
    assert_eq!(groups.len(), 3, "{answer}");
    let mut seen = BTreeSet::new();
    for group in groups {
        assert_eq!(group.as_array().expect("copies").len(), copies, "{group}");
        let nodes = holders(group, |copy| copy["node"].as_str().expect("a node"));
        assert_eq!(nodes.len(), copies, "{group}");
        seen.extend(nodes);
    }
    let nodes = answer["nodes"].as_object().expect("nodes");
    let named: BTreeSet<&str> = nodes.keys().map(String::as_str).collect();
    assert_eq!(named, seen, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_holds_no_copy_cannot_be_the_only_one() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let path = "/logs/_search_shards?preference=_only_nodes:c1";
    let (status, answer) = cluster.call(at, Method::GET, path, None).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["reason"],
        "no data nodes with criteria [c1] found for shard: [logs][0]"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn shard_stores_lists_every_copy_and_its_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let all = cluster.get(at, "/logs/_shard_stores?status=all").await;
    let unwell = cluster.get(at, "/logs/_shard_stores").await;

    let mut kinds = Vec::new();
    for shard in ["0", "1", "2"] {
        let stores = all["indices"]["logs"]["shards"][shard]["stores"]
            .as_array()
            .expect("stores");
        assert_eq!(stores.len(), 2, "{all}");
        kinds.extend(
            stores
                .iter()
                .map(|store| store["allocation"].as_str().expect("a kind")),
        );
    }
    kinds.sort_unstable();
    assert_eq!(kinds, [["primary"; 3], ["replica"; 3]].concat(), "{all}");
    assert_eq!(unwell["indices"], serde_json::json!({}), "{unwell}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_reads_the_source_of_a_document() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let id = cluster.get(at, "/logs/_search?size=1&q=n:3").await["hits"]["hits"][0]["_id"].take();
    let path = format!("/logs/_source/{}?_source=n", id.as_str().expect("an id"));

    for name in ["c1", "n1", "n2"] {
        let source = cluster.get(cluster.node(name), &path).await;
        assert_eq!(source, serde_json::json!({"n": 3}), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cat_tasks_lists_the_tasks_of_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");

    let path = "/_cat/tasks?format=json&actions=*tasks/lists&h=action,node,task_id";
    let rows = cluster.get(at, path).await;
    let one = cluster.get(at, &format!("{path}&nodes=_local")).await;
    let (refused, _) = cluster
        .call(at, Method::GET, "/_cat/tasks?bogus", None)
        .await;

    let nodes = holders(&rows, |row| row["node"].as_str().expect("a name"));
    assert_eq!(nodes, BTreeSet::from(["c1", "n1", "n2", "n3"]), "{rows}");
    assert_eq!(
        holders(&one, |row| row["node"].as_str().expect("a name")).len(),
        1,
        "{one}"
    );
    assert_eq!(refused, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn search_shards_shows_those_of_a_slice() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let path = "/logs/_search_shards";

    for (body, shards) in [
        (r#"{"slice":{"id":0,"max":2}}"#, vec![0, 2]),
        (r#"{"slice":{"id":1,"max":2}}"#, vec![1]),
        ("{}\n", vec![0, 1, 2]),
    ] {
        let (status, answer) = cluster.call(at, Method::POST, path, Some(body)).await;

        assert_eq!(status, StatusCode::OK, "{answer}");
        let copies = answer["shards"].as_array().expect("shards");
        let mut shown: Vec<u64> = copies
            .iter()
            .map(|copies| copies[0]["shard"].as_u64().expect("a number"))
            .collect();
        shown.sort_unstable();
        assert_eq!(shown, shards, "{body}: {answer}");
    }
}
