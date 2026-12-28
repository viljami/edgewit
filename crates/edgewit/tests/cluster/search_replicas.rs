//! Copies that only search in a cluster (ADR 0144): on the nodes with the `search` role, from the repository the primary
//! uploads to; and `_scale`, which leaves an index only those.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, remote_store::storage};

const LOGS: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0,"number_of_search_replicas":1},
    "mappings":{"properties":{"n":{"type":"integer"}}}}"#;
const GREEN: &str = "/_cluster/health?wait_for_status=green&timeout=30s";

/// A cluster with search nodes `s1` and `s2`, and `logs` with ten documents; and the node to ask.
async fn logs() -> (Cluster, usize) {
    let mut cluster = Cluster::start_with(storage).await;
    for name in ["s1", "s2"] {
        cluster.add_node(name, "search");
    }
    cluster.wait_for_nodes(0, 6).await;
    let at = cluster.logs(LOGS).await;
    cluster.get(at, GREEN).await;
    (cluster, at)
}

/// The kind and node of each copy of `logs`, sorted.
async fn copies(cluster: &Cluster, at: usize) -> Vec<(String, String)> {
    let shards = cluster
        .get(at, "/_cat/shards/logs?format=json&h=prirep,node")
        .await;
    let text = |value: &Value| value.as_str().unwrap_or("-").to_owned();
    let mut copies: Vec<_> = shards
        .as_array()
        .expect("shards")
        .iter()
        .map(|shard| (text(&shard["prirep"]), text(&shard["node"])))
        .collect();
    copies.sort();
    copies
}

/// How many copies of `logs` are of `kind`, all on nodes whose name starts with `on`.
async fn count_of(cluster: &Cluster, at: usize, kind: &str, on: &str) -> usize {
    let copies = copies(cluster, at).await;
    let of_kind: Vec<_> = copies.iter().filter(|(is, _)| is == kind).collect();
    assert!(
        of_kind.iter().all(|(_, node)| node.starts_with(on)),
        "{copies:?}"
    );
    of_kind.len()
}

async fn scale(cluster: &Cluster, at: usize, only: bool) -> (StatusCode, Value) {
    let body = json!({ "search_only": only }).to_string();
    cluster
        .call(at, Method::POST, "/logs/_scale", Some(&body))
        .await
}

async fn write(cluster: &Cluster, at: usize, id: u32) -> (StatusCode, Value) {
    let body = json!({ "n": id }).to_string();
    let path = format!("/logs/_doc/{id}?refresh=true");
    cluster.call(at, Method::PUT, &path, Some(&body)).await
}

/// Waits until a search without a preference finds `count` documents.
async fn found(cluster: &Cluster, at: usize, count: u64) {
    cluster
        .wait(at, "/logs/_count", |counted| counted["count"] == count)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn searches_go_to_the_search_nodes_and_writes_to_the_others() {
    let (mut cluster, at) = logs().await;
    assert_eq!(count_of(&cluster, at, "p", "n").await, 3);
    assert_eq!(count_of(&cluster, at, "s", "s").await, 3);
    found(&cluster, at, 10).await;
    let (status, written) = write(&cluster, at, 10).await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    assert_eq!(written["_shards"]["total"], 2, "{written}");
    found(&cluster, at, 11).await;
    // A document that changed and one that is gone.
    write(&cluster, at, 10).await;
    let gone = "/logs/_doc/0?refresh=true";
    cluster.call(at, Method::DELETE, gone, None).await;
    found(&cluster, at, 10).await;

    let recovery = cluster.get(at, "/logs/_recovery").await;
    let searching = recovery["logs"]["shards"].as_array().expect("shards");
    let searching = searching
        .iter()
        .filter(|copy| copy["target"]["name"] == "s1" || copy["target"]["name"] == "s2");
    for copy in searching {
        assert_eq!(copy["type"], "EMPTY_STORE", "{copy}");
        assert_eq!(copy["primary"], false, "{copy}");
    }
    let routing = cluster.get(at, "/_cluster/state/routing_table/logs").await;
    let shard = &routing["routing_table"]["indices"]["logs"]["shards"]["0"];
    let only: Vec<_> = shard.as_array().expect("copies").iter().collect();
    assert_eq!(only.len(), 2, "{shard}");
    assert!(
        only.iter()
            .all(|copy| copy["searchOnly"] != copy["primary"]),
        "{shard}"
    );

    // Without a search node, searches that name no copy have none, and the others still answer.
    for name in ["s1", "s2"] {
        let node = cluster.node(name);
        cluster.stop(node).await;
    }
    let yellow = |health: &Value| health["status"] == "yellow" && health["unassigned_shards"] == 3;
    cluster.wait(at, "/_cluster/health", yellow).await;
    let (status, refused) = cluster.call(at, Method::GET, "/logs/_search", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert_eq!(refused["error"]["reason"], "all shards failed");
    for preference in ["_primary", "xyz"] {
        let path = format!("/logs/_count?preference={preference}");
        assert_eq!(cluster.get(at, &path).await["count"], 10);
    }
    let strict = r#"{"persistent":{"cluster.routing.search_replica.strict":false}}"#;
    let settings = "/_cluster/settings";
    cluster.call(at, Method::PUT, settings, Some(strict)).await;
    assert_eq!(cluster.get(at, "/logs/_count").await["count"], 10);
    let explained = cluster.get(at, "/_cluster/allocation/explain").await;
    assert_eq!(explained["primary"], false, "{explained}");
    let deciders = explained["node_allocation_decisions"][0]["deciders"].as_array();
    assert!(
        deciders
            .expect("deciders")
            .iter()
            .any(|decider| decider["decider"] == "search_replica_allocation"),
        "{explained}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_search_nodes_copies_start_again_on_another() {
    let (mut cluster, at) = logs().await;
    found(&cluster, at, 10).await;
    let lost = cluster.node("s1");
    cluster.stop(lost).await;
    let on_the_other = |shards: &Value| {
        let shards = shards.as_array().expect("shards");
        shards
            .iter()
            .filter(|shard| shard["node"] == "s2" && shard["state"] == "STARTED")
            .count()
            == 3
    };
    cluster
        .wait(at, "/_cat/shards/logs?format=json", on_the_other)
        .await;
    found(&cluster, at, 10).await;
    // Whatever is written meanwhile, the node that returns shows no older state for long.
    write(&cluster, at, 10).await;
    cluster.restart(lost);
    cluster.wait_for_nodes(at, 6).await;
    let two = r#"{"index.number_of_search_replicas":2}"#;
    let settings = "/logs/_settings";
    cluster.call(at, Method::PUT, settings, Some(two)).await;
    cluster.get(at, GREEN).await;
    let nodes = cluster.get(at, "/_nodes").await;
    let nodes = nodes["nodes"].as_object().expect("nodes");
    let (id, _) = nodes
        .iter()
        .find(|(_, node)| node["name"] == "s1")
        .expect("s1");
    let own = format!("/logs/_count?preference=_only_nodes:{id}");
    cluster
        .wait(at, &own, |counted| counted["count"] == 11)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_is_left_only_its_search_copies_and_gets_the_others_back() {
    let (cluster, at) = logs().await;
    let (_, written) = write(&cluster, at, 10).await;
    assert_eq!(written["result"], "created");
    let (status, scaled) = scale(&cluster, at, true).await;
    assert_eq!(status, StatusCode::OK, "{scaled}");
    assert_eq!(scaled, json!({"acknowledged": true}));

    assert_eq!(count_of(&cluster, at, "s", "s").await, 3);
    let left = copies(&cluster, at).await;
    assert_eq!(left.len(), 3, "{left:?}");
    assert_eq!(cluster.get(at, "/_cluster/health").await["status"], "green");
    found(&cluster, at, 11).await;
    let (status, refused) = write(&cluster, at, 11).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        refused["error"]["reason"],
        "index [logs] blocked by: [FORBIDDEN/20/index scaled down];"
    );
    let line = "{\"index\":{\"_id\":\"11\"}}\n{\"n\":11}\n";
    let bulk = "/logs/_bulk";
    let (_, bulk) = cluster.call(at, Method::POST, bulk, Some(line)).await;
    assert_eq!(bulk["items"][0]["index"]["status"], 403, "{bulk}");
    let (status, away) = cluster.call(at, Method::GET, "/logs/_doc/1", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{away}");
    let shown = cluster.get(at, "/logs/_settings").await;
    let blocks = &shown["logs"]["settings"]["index"]["blocks"];
    assert_eq!(*blocks, json!({"search_only": "true"}));
    let (status, again) = scale(&cluster, at, true).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        again["error"]["reason"],
        "Index [logs] is already in search-only mode"
    );

    let (status, scaled) = scale(&cluster, at, false).await;
    assert_eq!(status, StatusCode::OK, "{scaled}");
    cluster.get(at, GREEN).await;
    assert_eq!(count_of(&cluster, at, "p", "n").await, 3);
    let (status, written) = write(&cluster, at, 11).await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    for preference in ["_primary", "_search_replica"] {
        let path = format!("/logs/_count?preference={preference}");
        cluster
            .wait(at, &path, |counted| counted["count"] == 12)
            .await;
        let path = format!("/logs/_search_shards?preference={preference}");
        let asked = cluster.get(at, &path).await;
        for copies in asked["shards"].as_array().expect("shards") {
            let only: Vec<&Value> = copies
                .as_array()
                .into_iter()
                .flatten()
                .map(|copy| &copy["searchOnly"])
                .collect();
            assert_eq!(only, [preference == "_search_replica"], "{asked}");
        }
    }
    let (_, seen) = cluster.call(at, Method::GET, "/logs/_doc/1", None).await;
    assert_eq!(seen["found"], true, "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scale_whose_upload_fails_leaves_the_index_as_it_was() {
    let mut cluster = Cluster::start_with(storage).await;
    let at = cluster.logs(super::LOGS).await;
    let lost = cluster.follower().await;
    cluster.stop(lost).await;
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "red")
        .await;
    let (status, refused) = scale(&cluster, at, true).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    let reason = refused["error"]["reason"].as_str().expect("a reason");
    assert!(reason.starts_with("the index was not scaled"), "{refused}");
    cluster.restart(lost);
    cluster.wait_for_nodes(at, 4).await;
    cluster.get(at, GREEN).await;
    let (status, written) = write(&cluster, at, 10).await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    let shown = cluster.get(at, "/logs/_settings").await;
    let blocks = &shown["logs"]["settings"]["index"]["blocks"];
    assert_eq!(*blocks, Value::Null, "{shown}");
}
