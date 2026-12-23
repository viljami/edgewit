//! A node with more searches than it lets wait refuses the parts of a search that other nodes ask it for (ADR 0139):
//! another copy answers, or the shard counts as failed.

use std::time::Duration;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, slow};

const SEARCH: &str = r#"{"size":0,"track_total_hits":true}"#;

/// One thread for searches, and one more search may wait.
async fn one_at_a_time() -> Cluster {
    Cluster::start_with(|_| {
        ["size", "queue_size"]
            .map(|key| (format!("thread_pool.search.{key}"), "1".to_owned()))
            .into()
    })
    .await
}

/// Creates `index` with `shards` primaries and `replicas` of each, holding [`slow::documents`].
async fn fill(cluster: &Cluster, index: &str, (shards, replicas): (u32, u32)) {
    let at = cluster.node("c1");
    let settings =
        json!({"settings": {"number_of_shards": shards, "number_of_replicas": replicas}});
    let (status, created) = cluster
        .call(
            at,
            Method::PUT,
            &format!("/{index}"),
            Some(&settings.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let green = |health: &Value| health["status"] == "green";
    cluster.wait(at, "/_cluster/health", green).await;
    let bulk = format!("/{index}/_bulk?refresh=true");
    let (_, bulk) = cluster
        .call(at, Method::POST, &bulk, Some(&slow::documents()))
        .await;
    assert_eq!(bulk["errors"], false, "{bulk}");
}

async fn queue(cluster: &Cluster, at: usize) -> Value {
    let stats = cluster.get(at, "/_nodes/_local/stats/thread_pool").await;
    let nodes = stats["nodes"].as_object().expect("nodes");
    nodes.values().next().expect("a node")["thread_pool"]["search"].clone()
}

/// Runs `check` while node `at` works on one search and lets another wait, both of its own shard of `held`.
async fn while_busy<T>(cluster: &Cluster, at: usize, check: impl Future<Output = T>) -> T {
    let forever = slow::search(&json!({}));
    let path = "/held/_search?preference=_only_local";
    let search = || cluster.try_call(at, Method::POST, path, Some(&forever));
    let checked = async {
        loop {
            let pool = queue(cluster, at).await;
            if pool["active"] == 1 && pool["queue"] == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let checked = check.await;
        let pool = queue(cluster, at).await;
        assert_eq!(pool["queue"], 1, "the node was not busy all along: {pool}");
        checked
    };
    tokio::select! {
        checked = checked => checked,
        ended = async { tokio::join!(search(), search()) } => panic!("the slow searches ended: {ended:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_node_refuses_its_part_of_a_search_and_the_next_copy_answers() {
    let cluster = one_at_a_time().await;
    // Every data node has a third of `alone`, and a copy of each shard of `held`.
    fill(&cluster, "alone", (3, 0)).await;
    fill(&cluster, "held", (1, 2)).await;
    let (busy, asked) = (cluster.node("n1"), cluster.node("c1"));
    let nodes = cluster.get(busy, "/_nodes/_local").await;
    let id = nodes["nodes"]
        .as_object()
        .and_then(|nodes| nodes.keys().next());
    let id = id.expect("a node").clone();

    let first = format!("/held/_search?preference=_prefer_nodes:{id}");
    let only = format!("/held/_search?preference=_only_nodes:{id}");
    let ((next, some), (none, counted)) = while_busy(&cluster, busy, async {
        let post = |path: String, body: &'static str| {
            let cluster = &cluster;
            async move { cluster.call(asked, Method::POST, &path, Some(body)).await }
        };
        (
            (
                post(first, SEARCH).await,
                post("/alone/_search".to_owned(), SEARCH).await,
            ),
            (
                post(only, SEARCH).await,
                post("/alone/_count".to_owned(), "").await,
            ),
        )
    })
    .await;

    let (status, body) = next;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["_shards"],
        json!({"total": 1, "successful": 1, "skipped": 0, "failed": 0})
    );
    assert_eq!(body["hits"]["total"]["value"], slow::DOCS);

    for (status, body) in [some, counted] {
        assert_eq!(status, StatusCode::OK, "{body}");
        let shards = &body["_shards"];
        assert_eq!(
            (&shards["successful"], &shards["failed"]),
            (&json!(2), &json!(1)),
            "{body}"
        );
        let failure = &shards["failures"][0];
        assert_eq!(
            (&failure["index"], &failure["node"]),
            (&json!("alone"), &json!(id))
        );
        assert_eq!(
            failure["reason"]["type"], "rejected_execution_exception",
            "{body}"
        );
    }

    let (status, body) = none;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["type"], "search_phase_execution_exception");
    assert_eq!(body["error"]["reason"], "all shards failed");
    assert_eq!(body["error"]["failed_shards"][0]["index"], "held");
    let reason = body["error"]["root_cause"][0]["reason"]
        .as_str()
        .expect("a reason");
    assert!(
        reason.contains("[name = n1/search, queue capacity = 1,"),
        "{body}"
    );
}
