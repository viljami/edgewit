//! Index tiers in a cluster (ADR 0517): an index moves to the nodes with the `warm` role and back while it is written to
//! and searched. The texts are those OpenSearch 3.10.1 answers.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS, remote_store::storage};

/// Sends a `POST` to node `at`: why it was refused, or `acknowledged`.
async fn post(cluster: &Cluster, at: usize, path: &str) -> String {
    let (status, answer) = cluster.call(at, Method::POST, path, None).await;
    if status == StatusCode::OK {
        assert_eq!(answer, json!({"acknowledged": true}));
        return "acknowledged".to_owned();
    }
    let reason = answer["error"]["reason"].as_str();
    reason.expect("a reason").to_owned()
}

/// Waits until `logs` is on `tier`, and answers its settings.
async fn on_tier(cluster: &Cluster, at: usize, tier: &str) -> Value {
    let settled = cluster
        .wait(at, "/logs/_settings", |settings| {
            settings["logs"]["settings"]["index"]["tiering"]["state"] == tier
        })
        .await;
    settled["logs"]["settings"]["index"].clone()
}

/// The nodes of the started primaries of `logs`, sorted, each once.
async fn primaries(cluster: &Cluster, at: usize) -> Vec<String> {
    let path = "/_cat/shards/logs?format=json&h=node,prirep,state";
    let shards = cluster.get(at, path).await;
    let shards = shards.as_array().expect("shards").iter();
    let mut nodes: Vec<String> = shards
        .filter(|shard| shard["prirep"] == "p" && shard["state"] == "STARTED")
        .filter_map(|shard| Some(shard["node"].as_str()?.to_owned()))
        .collect();
    nodes.sort();
    nodes.dedup();
    nodes
}

/// Writes document `n`, then finds all of the first `n + 1`.
async fn writes_and_searches(cluster: &Cluster, at: usize, n: u64) {
    let body = json!({ "n": n }).to_string();
    let path = format!("/logs/_doc/{n}?refresh=true");
    let (status, written) = cluster.call(at, Method::PUT, &path, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    let found = cluster.get(at, "/logs/_search?size=0").await;
    assert_eq!(found["_shards"]["failed"], 0, "{found}");
    assert_eq!(found["hits"]["total"]["value"], n + 1, "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_moves_to_a_warm_node_and_back() {
    let mut cluster = Cluster::start_with(storage).await;
    let at = cluster.logs(LOGS).await;
    assert_eq!(
        post(&cluster, at, "/logs/_tier/warm").await,
        "Rejecting tiering request for index [logs] because there are no nodes found with the warm role"
    );
    cluster.add_node("w1", "warm");
    cluster.wait_for_nodes(at, 5).await;

    // Its filter keeps it where it is, so that the move does not end.
    let keep = Some(r#"{"index.routing.allocation.exclude._name":"w1"}"#);
    let (status, set) = cluster.call(at, Method::PUT, "/logs/_settings", keep).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(post(&cluster, at, "/logs/_tier/warm").await, "acknowledged");
    assert_eq!(post(&cluster, at, "/logs/_tier/warm").await, "acknowledged");
    for node in 0..cluster.nodes.len() {
        let moving = cluster.get(node, "/_tier/all?format=json").await;
        let row = json!([{
            "index": "logs",
            "state": "RUNNING_SHARD_RELOCATION",
            "source": "HOT",
            "target": "WARM",
        }]);
        assert_eq!(moving, row);
    }
    let status = cluster.get(at, "/logs/_tier").await;
    assert_eq!(
        status["tiering_status"]["shard_level_status"],
        json!({"running": 0, "total": 6, "pending": 6, "succeeded": 0})
    );
    assert_eq!(
        post(&cluster, at, "/_tier/_cancel/logs").await,
        "acknowledged"
    );
    on_tier(&cluster, at, "HOT").await;

    let free = Some(r#"{"index.routing.allocation.exclude._name":null}"#);
    let (status, set) = cluster.call(at, Method::PUT, "/logs/_settings", free).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let follower = cluster.follower().await;
    assert_eq!(
        post(&cluster, follower, "/logs/_tier/warm").await,
        "acknowledged"
    );
    writes_and_searches(&cluster, at, 10).await;
    let settings = on_tier(&cluster, at, "WARM").await;
    assert_eq!(settings["warm"], "true");
    assert_eq!(settings["composite_store"]["type"], "tiered-storage");
    assert_eq!(primaries(&cluster, at).await, ["w1"]);
    let health = cluster.get(at, "/_cluster/health/logs").await;
    assert_eq!(health["status"], "yellow", "{health}");
    assert_eq!(health["unassigned_shards"], 3, "{health}");
    writes_and_searches(&cluster, at, 11).await;

    assert_eq!(post(&cluster, at, "/logs/_tier/hot").await, "acknowledged");
    writes_and_searches(&cluster, at, 12).await;
    on_tier(&cluster, at, "HOT").await;
    cluster
        .wait(at, "/_cluster/health/logs", |health| {
            health["status"] == "green"
        })
        .await;
    assert!(!primaries(&cluster, at).await.contains(&"w1".to_owned()));
    writes_and_searches(&cluster, at, 13).await;
}
