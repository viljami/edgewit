//! A search asks the next copy of a shard when a node is gone or no longer holds it (ADR 0137), as OpenSearch does.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// From the moment a node is killed until the cluster has noticed, every search still reads every document: the
/// cluster state names the node as a holder of shards all that time.
#[tokio::test(flavor = "multi_thread")]
async fn searches_go_on_while_nobody_has_noticed_that_a_node_is_gone() {
    let mut cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let lost = cluster.follower().await;
    cluster.stop(lost).await;

    let asked = [
        ("/logs/_search", "/hits/total/value"),
        ("/logs/_count", "/count"),
        ("/logs/_search?scroll=1m", "/hits/total/value"),
        (
            "/logs/_search/point_in_time?keep_alive=1m",
            "/_shards/successful",
        ),
        (
            "/logs/_validate/query?all_shards=true",
            "/_shards/successful",
        ),
    ];
    let mut rounds = 0;
    loop {
        for (path, found) in asked {
            let (status, answer) = cluster.call(at, Method::POST, path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}, round {rounds}: {answer}");
            let all = if found == "/_shards/successful" {
                3
            } else {
                10
            };
            assert_eq!(answer.pointer(found), Some(&json!(all)), "{path}: {answer}");
            assert_eq!(answer["_shards"]["failed"], 0, "{path}: {answer}");
            close(&cluster, at, &answer).await;
        }
        rounds += 1;
        let health = cluster.get(at, "/_cluster/health").await;
        if health["number_of_nodes"] == 3 {
            break;
        }
    }
    assert!(rounds > 1, "the cluster noticed before the first search");
}

/// Closes the scroll or point in time that `answer` opened: a node keeps only so many of them.
async fn close(cluster: &Cluster, at: usize, answer: &Value) {
    for (path, id) in [
        ("/_search/scroll", "_scroll_id"),
        ("/_search/point_in_time", "pit_id"),
    ] {
        let Some(open) = answer.get(id) else { continue };
        let body = json!({ id.trim_start_matches('_'): [open] }).to_string();
        let (status, closed) = cluster.call(at, Method::DELETE, path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {closed}");
    }
}

/// OpenSearch 3.10.1's answers for an index whose primaries no node may hold.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_without_any_copy_to_read_is_a_503() {
    let cluster = Cluster::start().await;
    let index = r#"{"settings":{"number_of_shards":2,"number_of_replicas":0,
        "index.routing.allocation.require._name":"nobody"}}"#;
    let create = "/logs?wait_for_active_shards=0";
    let (status, created) = cluster.call(0, Method::PUT, create, Some(index)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let refusal = |phase: &str| -> Value {
        json!({"error": {"root_cause": [], "type": "search_phase_execution_exception",
            "reason": "all shards failed", "phase": phase, "grouped": true, "failed_shards": []},
            "status": 503})
    };
    for (path, phase) in [
        ("_search", "query"),
        ("_count", "query"),
        ("_search?scroll=1m", "query"),
        ("_search/point_in_time?keep_alive=1m", "create_pit"),
    ] {
        let path = format!("/logs/{path}");
        let (status, answer) = cluster.call(0, Method::POST, &path, None).await;
        assert_eq!(
            (status, answer),
            (StatusCode::SERVICE_UNAVAILABLE, refusal(phase)),
            "{path}"
        );
    }
}
