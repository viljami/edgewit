//! A search over three nodes stops on each of them at its `timeout`, and when its client leaves (ADR 0115).

use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, cpu, slow};

#[tokio::test(flavor = "multi_thread")]
async fn every_node_stops_at_the_timeout_and_when_the_client_leaves() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let index = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#;
    let (status, _) = cluster.call(at, Method::PUT, "/slow", Some(index)).await;
    assert_eq!(status, StatusCode::OK);
    let bulk = "/slow/_bulk?refresh=true";
    let (_, bulk) = cluster
        .call(at, Method::POST, bulk, Some(&slow::documents()))
        .await;
    assert_eq!(bulk["errors"], false);

    let late = slow::search(&json!({"timeout": "1s"}));
    for path in ["/slow/_search", "/slow/_search?timeout=1s"] {
        let started = Instant::now();
        let (status, answer) = cluster.call(at, Method::POST, path, Some(&late)).await;
        let took = started.elapsed();
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["timed_out"], true);
        assert_eq!(answer["_shards"]["successful"], 3);
        assert!(took < Duration::from_secs(2), "{path} took {took:?}");
    }

    let path = "/slow/_search?allow_partial_search_results=false";
    let (status, refused) = cluster.call(at, Method::POST, path, Some(&late)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["caused_by"]["reason"], "Time exceeded");

    let forever = slow::search(&json!({}));
    let path = "/slow/_search?cancel_after_time_interval=300ms";
    let (status, refused) = cluster.call(at, Method::POST, path, Some(&forever)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    let several = format!("{{\"cancel_after_time_interval\": \"300ms\"}}\n{forever}\n");
    let (_, answer) = cluster
        .call(at, Method::POST, "/slow/_msearch", Some(&several))
        .await;
    for error in [&refused["error"], &answer["responses"][0]["error"]] {
        assert_eq!(
            error["failed_shards"][0]["reason"]["reason"],
            "cancelled task with reason: Cancellation timeout of 300ms is expired"
        );
    }

    let left = cluster.try_call(at, Method::POST, "/slow/_search", Some(&forever));
    let left = tokio::time::timeout(Duration::from_millis(500), left).await;
    assert!(left.is_err(), "the search ended before its client left");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let ticks = || -> Vec<u64> {
        cluster
            .nodes
            .iter()
            .map(|node| {
                let child = node.child.as_ref().expect("a running node");
                cpu::ticks(child.id().expect("a process id"))
            })
            .collect()
    };
    let before = ticks();
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (node, (before, after)) in cluster.nodes.iter().zip(before.into_iter().zip(ticks())) {
        let used = after - before;
        assert!(
            used < 40,
            "{} still used {used} ticks in a second",
            node.name
        );
    }
}
