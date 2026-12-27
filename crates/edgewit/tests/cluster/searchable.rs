//! Indices searched from a snapshot in a cluster (ADR 0143): their shards are on the nodes with the `warm` role, and one
//! whose node is lost starts again on another without a copy.

use std::path::Path;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

fn repository(dir: &Path) -> Vec<(String, String)> {
    vec![(
        "path.repo".to_owned(),
        dir.join("repo").display().to_string(),
    )]
}

/// Restores `logs` of snapshot `s` as `cold`, searched from it, with `replicas`.
async fn restore(cluster: &Cluster, at: usize, replicas: u32) -> (StatusCode, Value) {
    let body = json!({
        "storage_type": "remote_snapshot",
        "indices": "logs",
        "rename_pattern": "logs",
        "rename_replacement": "cold",
        "index_settings": {"number_of_replicas": replicas},
    });
    let path = "/_snapshot/r/s/_restore?wait_for_completion=true";
    let body = body.to_string();
    cluster.call(at, Method::POST, path, Some(&body)).await
}

/// The nodes of the shards of `index`, sorted, each once.
async fn nodes(cluster: &Cluster, at: usize, index: &str) -> Vec<String> {
    let path = format!("/_cat/shards/{index}?format=json&h=node");
    let shards = cluster.get(at, &path).await;
    let mut nodes: Vec<String> = shards
        .as_array()
        .expect("shards")
        .iter()
        .filter_map(|shard| Some(shard["node"].as_str()?.to_owned()))
        .collect();
    nodes.sort();
    nodes.dedup();
    nodes
}

/// Waits until every shard is there, then checks that `cold` answers with every document.
async fn answers(cluster: &Cluster, at: usize) {
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "green")
        .await;
    let sum = r#"{"size":0,"aggs":{"sum":{"sum":{"field":"n"}}}}"#;
    let (_, found) = cluster
        .call(at, Method::POST, "/cold/_search", Some(sum))
        .await;
    assert_eq!(
        found["_shards"],
        json!({"total": 3, "successful": 3, "skipped": 0, "failed": 0})
    );
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
    assert_eq!(found["aggregations"]["sum"]["value"], 45.0, "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_is_searched_on_warm_nodes_whichever_are_left() {
    let mut cluster = Cluster::start_with(repository).await;
    let at = cluster.logs(LOGS).await;
    let body = r#"{"type":"fs","settings":{"location":"r"}}"#;
    let (status, _) = cluster
        .call(at, Method::PUT, "/_snapshot/r", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK);
    let take = "/_snapshot/r/s?wait_for_completion=true";
    let (_, taken) = cluster.call(at, Method::PUT, take, None).await;
    assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
    let (status, refused) = restore(&cluster, at, 0).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let warm = ["w1", "w2"].map(|name| cluster.add_node(name, "warm"));
    cluster.wait_for_nodes(at, 6).await;
    let (status, restored) = restore(&cluster, at, 0).await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    answers(&cluster, at).await;
    assert_eq!(nodes(&cluster, at, "cold").await, ["w1", "w2"]);
    assert_eq!(nodes(&cluster, at, "logs").await, ["n1", "n2", "n3"]);

    let (_, write) = cluster
        .call(at, Method::PUT, "/cold/_doc/1", Some("{}"))
        .await;
    assert_eq!(
        write["error"]["reason"],
        "index [cold] blocked by: [FORBIDDEN/13/remote index is read-only];"
    );
    let (status, kept) = cluster
        .call(at, Method::DELETE, "/_snapshot/r/s", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{kept}");

    // Its shards had no replica.
    cluster.stop(warm[0]).await;
    cluster
        .wait(at, "/_cat/shards/cold?format=json&h=node", |shards| {
            let shards = shards.as_array().expect("shards");
            shards.iter().all(|shard| shard["node"] == "w2")
        })
        .await;
    answers(&cluster, at).await;

    let prune = "/_filecache/prune";
    let (_, pruned) = cluster.call(at, Method::POST, prune, None).await;
    assert_eq!(pruned["summary"]["total_nodes_targeted"], 1, "{pruned}");
    assert!(pruned["total_pruned_bytes"].as_u64() > Some(0), "{pruned}");
    let of_data = "/_filecache/prune?nodes=n1";
    let (status, refused) = cluster.call(at, Method::POST, of_data, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    answers(&cluster, at).await;

    // With a replica, each shard has a copy on both.
    cluster.restart(warm[0]);
    let replicas = Some(r#"{"index.number_of_replicas":1}"#);
    let (status, set) = cluster
        .call(at, Method::PUT, "/cold/_settings", replicas)
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    cluster
        .wait(at, "/_cluster/health/cold", |health| {
            health["active_shards"] == 6
        })
        .await;
    answers(&cluster, at).await;
    let (_, pruned) = cluster.call(at, Method::POST, prune, None).await;
    let summary = &pruned["summary"];
    assert_eq!(summary["total_nodes_targeted"], 2, "{pruned}");
    assert_eq!(summary["successful_nodes"], 2, "{pruned}");
    assert_eq!(
        pruned["nodes"].as_object().map(serde_json::Map::len),
        Some(2)
    );
    let recovery = cluster.get(at, "/cold/_recovery").await;
    let shards = recovery["cold"]["shards"].as_array().expect("shards");
    let primary = shards.iter().find(|shard| shard["primary"] == true);
    assert_eq!(
        primary.expect("a primary")["type"],
        "SNAPSHOT",
        "{recovery}"
    );

    let (status, gone) = cluster.call(at, Method::DELETE, "/cold", None).await;
    assert_eq!(status, StatusCode::OK, "{gone}");
    let (status, gone) = cluster
        .call(at, Method::DELETE, "/_snapshot/r/s", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{gone}");
    let segments = cluster.dir.path().join("repo/r/_searchable");
    assert_eq!(std::fs::read_dir(segments).map_or(0, Iterator::count), 0);
}
