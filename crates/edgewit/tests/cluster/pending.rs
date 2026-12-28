//! The cluster manager's task queue in a cluster (ADR 0061): metadata changes sent at once wait in it, and any node
//! lists them with `GET /_cluster/pending_tasks`, answered by the manager.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use futures_util::future::join_all;
use http::{Method, StatusCode};
use serde_json::Value;

use super::Cluster;

const ONE_SHARD: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":0}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn index_creations_sent_at_once_wait_in_the_managers_queue() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    let done = AtomicBool::new(false);
    let create = async {
        let paths: Vec<String> = (0..12).map(|i| format!("/burst-{i}")).collect();
        let answers = join_all(
            paths
                .iter()
                .map(|path| cluster.call(coordinator, Method::PUT, path, Some(ONE_SHARD))),
        )
        .await;
        done.store(true, Ordering::SeqCst);
        answers
    };
    let watch = async {
        let (mut seen, mut listed) = (Vec::<Value>::new(), Vec::<Value>::new());
        while !done.load(Ordering::SeqCst) {
            let body = cluster.get(coordinator, "/_cluster/pending_tasks").await;
            seen.extend(body["tasks"].as_array().cloned().unwrap_or_default());
            let rows = cluster
                .get(coordinator, "/_cat/pending_tasks?format=json")
                .await;
            listed.extend(rows.as_array().cloned().unwrap_or_default());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        (seen, listed)
    };
    let (answers, (seen, listed)) = tokio::join!(create, watch);
    for (status, body) in &answers {
        assert_eq!(*status, StatusCode::OK, "{body}");
    }
    let creation = |tasks: &[Value]| {
        let of_burst = tasks.iter().find(|task| {
            task["source"]
                .as_str()
                .is_some_and(|source| source.starts_with("create-index [burst-"))
        });
        of_burst
            .cloned()
            .unwrap_or_else(|| panic!("no index creation was ever pending: {tasks:?}"))
    };
    let row = creation(&listed);
    assert_eq!(row["priority"], "URGENT", "{row}");
    let order = row["insertOrder"].as_str().expect("text");
    assert!(order.parse::<u64>().is_ok(), "{row}");
    let creation = creation(&seen);
    assert_eq!(creation["priority"], "URGENT", "{creation}");
    assert!(creation["insert_order"].is_u64(), "{creation}");
    assert!(creation["executing"].is_boolean(), "{creation}");
    assert!(creation["time_in_queue_millis"].is_u64(), "{creation}");
    assert!(creation["time_in_queue"].is_string(), "{creation}");

    let follower = cluster.follower().await;
    let empty = cluster
        .wait(follower, "/_cluster/pending_tasks", |body| {
            body["tasks"].as_array().is_some_and(Vec::is_empty)
        })
        .await;
    assert_eq!(empty, serde_json::json!({"tasks": []}));
    let health = cluster.get(follower, "/_cluster/health").await;
    assert!(health["number_of_pending_tasks"].is_u64(), "{health}");
    let rows = cluster
        .get(follower, "/_cat/pending_tasks?format=json")
        .await;
    assert!(rows.is_array(), "{rows}");
}
