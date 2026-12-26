//! Balance (ADR 0024): a data node that joins later gets copies moved to it while writes go on, searches read
//! replicas as well as primaries, a forced refresh reaches the replicas, and `wait_for_active_shards` waits for
//! the copies a write asks for. A `_bulk` while a primary moves follows it to its new node.

use std::sync::atomic::{AtomicBool, Ordering};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// `logs` with six shards and a replica of each: twelve copies, four on each of three data nodes.
const SPREAD: &str = r#"{"settings":{"number_of_shards":6,"number_of_replicas":1},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

/// The copies on each node, by node name, from `_cat/shards`.
fn copies_by_node(rows: &Value) -> std::collections::BTreeMap<String, usize> {
    let mut by_node = std::collections::BTreeMap::new();
    for row in rows.as_array().into_iter().flatten() {
        if let Some(node) = row["node"].as_str() {
            *by_node.entry(node.to_owned()).or_default() += 1;
        }
    }
    by_node
}

/// `logs` with six shards and no replicas: two primaries on each of three data nodes, so one moves to a fourth.
const PRIMARIES: &str = r#"{"settings":{"number_of_shards":6,"number_of_replicas":0},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_bulk_follows_a_primary_that_moves() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(PRIMARIES).await;
    cluster.add_data_node("n4");
    cluster.wait_for_nodes(coordinator, 5).await;
    let moved = AtomicBool::new(false);
    // Bulks from several clients at once, until a primary has moved to the new node.
    let write = |client: usize| {
        let (cluster, moved) = (&cluster, &moved);
        async move {
            let mut written = 0;
            while !moved.load(Ordering::Relaxed) {
                let mut lines = Vec::new();
                for n in 0..12 {
                    let id = format!("{client}-{written}-{n}");
                    lines.push(json!({"index": {"_index": "logs", "_id": id}}).to_string());
                    lines.push(json!({"n": n, "tag": "moving"}).to_string());
                }
                let body = lines.join("\n") + "\n";
                let (status, bulk) = cluster
                    .call(
                        coordinator,
                        Method::POST,
                        "/_bulk?refresh=true",
                        Some(&body),
                    )
                    .await;
                assert_eq!(
                    (status, &bulk["errors"]),
                    (StatusCode::OK, &json!(false)),
                    "{bulk}"
                );
                written += 1;
            }
            written * 12
        }
    };
    let watch = async {
        let rows = cluster
            .wait(coordinator, "/_cat/shards?format=json", |rows| {
                let by_node = copies_by_node(rows);
                by_node.len() == 4 && by_node.values().all(|copies| *copies < 3)
            })
            .await;
        moved.store(true, Ordering::Relaxed);
        rows
    };
    let (written, _) = tokio::join!(futures_util::future::join_all((0..4).map(write)), watch);
    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    let counted = cluster.get(coordinator, "/logs/_count").await;
    assert_eq!(
        counted["count"],
        json!(10 + written.iter().sum::<usize>()),
        "{counted}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_joins_later_gets_copies_while_writes_go_on() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(SPREAD).await;
    let before = copies_by_node(&cluster.get(coordinator, "/_cat/shards?format=json").await);
    assert_eq!(
        before.values().copied().collect::<Vec<_>>(),
        [4, 4, 4],
        "{before:?}"
    );

    let joined = cluster.add_data_node("n4");
    cluster.wait_for_nodes(coordinator, 5).await;
    for n in 10..40 {
        let (status, written) = cluster
            .call(
                coordinator,
                Method::PUT,
                &format!("/logs/_doc/{n}"),
                Some(&json!({"n": n, "tag": "late"}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
    }
    let health = cluster
        .wait(
            coordinator,
            "/_cluster/health?wait_for_status=green&wait_for_no_relocating_shards=true&timeout=1s",
            |health| health["status"] == "green" && health["relocating_shards"] == 0,
        )
        .await;
    assert_eq!(health["active_shards"], 12, "{health}");
    let rows = cluster.get(coordinator, "/_cat/shards?format=json").await;
    let after = copies_by_node(&rows);
    assert_eq!(
        after.values().copied().collect::<Vec<_>>(),
        [3, 3, 3, 3],
        "{rows}"
    );
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row["state"] == "STARTED"),
        "{rows}"
    );

    let (status, refreshed) = cluster
        .call(coordinator, Method::POST, "/logs/_refresh", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    for preference in ["_primary", "_replica", "", "_prefer_nodes:", "session-1"] {
        let path = if preference == "_prefer_nodes:" {
            let id = cluster.get(joined, "/_nodes/_local").await["nodes"]
                .as_object()
                .and_then(|nodes| nodes.keys().next().cloned())
                .expect("the joined node's id");
            format!("/logs/_count?preference=_prefer_nodes:{id}")
        } else {
            format!("/logs/_count?preference={preference}")
        };
        let counted = cluster.get(coordinator, &path).await;
        assert_eq!(
            (&counted["count"], &counted["_shards"]["failed"]),
            (&json!(40), &json!(0)),
            "{path}: {counted}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_wait_for_copies_and_refresh_them() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(super::REPLICATED).await;
    // Refreshed only when asked to, so only a forced refresh makes a write searchable.
    let (status, created) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/fresh",
            Some(r#"{"settings":{"number_of_shards":1,"number_of_replicas":1,"refresh_interval":"-1"},
                "mappings":{"properties":{"n":{"type":"long"}}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;

    let (status, written) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/fresh/_doc/1?refresh=true&wait_for_active_shards=all",
            Some(r#"{"n":100}"#),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    assert_eq!(
        written["_shards"],
        json!({"total": 2, "successful": 2, "failed": 0}),
        "{written}"
    );
    // The forced refresh reached the replica: a search on the replica alone sees the write at once.
    let counted = cluster
        .get(coordinator, "/fresh/_count?preference=_replica")
        .await;
    assert_eq!(counted["count"], 1, "{counted}");
    let counted = cluster
        .get(coordinator, "/fresh/_count?preference=_primary")
        .await;
    assert_eq!(counted["count"], 1, "{counted}");

    let (status, refused) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/logs/_doc/never?wait_for_active_shards=3&timeout=1s",
            Some(r#"{"n":101}"#),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert_eq!(
        refused["error"]["type"], "unavailable_shards_exception",
        "{refused}"
    );
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?wait_for_active_shards=3&timeout=1s",
            Some("{\"index\":{\"_index\":\"logs\",\"_id\":\"never\"}}\n{\"n\":102}\n"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{bulk}");
    assert_eq!(bulk["items"][0]["index"]["status"], 503, "{bulk}");
    let (status, _) = cluster
        .call(coordinator, Method::GET, "/logs/_doc/never", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_takes_no_more_shards_of_an_index_than_its_limit() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    let body = r#"{"settings":{"number_of_shards":4,"number_of_replicas":0,
        "index.routing.allocation.total_shards_per_node":1}}"#;
    let path = "/logs?wait_for_active_shards=0";
    let (status, created) = cluster
        .call(coordinator, Method::PUT, path, Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");

    let waiting = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["active_primary_shards"] == 3
        })
        .await;
    assert_eq!(waiting["unassigned_shards"], 1, "{waiting}");
    let explained = cluster
        .get(coordinator, "/_cluster/allocation/explain")
        .await;
    let nodes = explained["node_allocation_decisions"].as_array().unwrap();
    for node in nodes {
        assert_eq!(
            node["deciders"][0]["explanation"],
            "too many shards [1] allocated to this node for index [logs], index setting \
             [index.routing.allocation.total_shards_per_node=1]",
            "{explained}"
        );
    }

    cluster.add_data_node("n4");
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    let rows = cluster
        .get(coordinator, "/_cat/shards/logs?format=json")
        .await;
    assert!(copies_by_node(&rows).values().all(|copies| *copies == 1));
}

/// ADR 0308.
#[tokio::test(flavor = "multi_thread")]
async fn an_index_says_which_of_its_copies_are_placed() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    let body = r#"{"settings":{"number_of_shards":1,"number_of_replicas":1,
        "index.routing.allocation.enable":"primaries"}}"#;
    let (status, created) = cluster
        .call(coordinator, Method::PUT, "/logs", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let health = cluster.get(coordinator, "/_cluster/health").await;
    assert_eq!(
        (&health["status"], &health["unassigned_shards"]),
        (&"yellow".into(), &1.into())
    );
    let explained = cluster
        .get(coordinator, "/_cluster/allocation/explain")
        .await;
    assert_eq!(
        explained["node_allocation_decisions"][0]["deciders"][0]["explanation"],
        "replica allocations are forbidden due to index setting [index.routing.allocation.enable=primaries]",
        "{explained}"
    );

    let change = Some(r#"{"index.routing.allocation.enable":null}"#);
    let (status, changed) = cluster
        .call(coordinator, Method::PUT, "/logs/_settings", change)
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
}
