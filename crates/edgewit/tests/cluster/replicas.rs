//! Replicas: a data node is lost and its shards' replicas take over without losing a write; the node comes back
//! as a replica holding what it missed.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, REPLICATED, WAITING};

#[tokio::test(flavor = "multi_thread")]
async fn replicas_take_over_a_lost_node_and_catch_it_up_when_it_returns() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let shards = cluster.get(coordinator, "/_cat/shards?format=json").await;
    let rows = shards.as_array().unwrap();
    assert_eq!(rows.len(), 6, "{shards}");
    assert!(rows.iter().all(|row| row["state"] == "STARTED"), "{shards}");
    for number in ["0", "1", "2"] {
        let nodes: Vec<&str> = rows
            .iter()
            .filter(|row| row["shard"] == number)
            .filter_map(|row| row["node"].as_str())
            .collect();
        assert!(nodes.len() == 2 && nodes[0] != nodes[1], "{shards}");
    }

    let lost = cluster.follower().await;
    cluster.stop(lost).await;
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["number_of_nodes"] == 3 && health["status"] == "green"
        })
        .await;
    assert_eq!(health["active_primary_shards"], 3, "{health}");
    let counted = cluster.get(coordinator, "/logs/_count").await;
    assert_eq!(
        (&counted["count"], &counted["_shards"]["failed"]),
        (&json!(10), &json!(0)),
        "{counted}"
    );
    for n in 10..15 {
        let (status, written) = cluster
            .call(
                coordinator,
                Method::PUT,
                &format!("/logs/_doc/{n}?refresh=true"),
                Some(&json!({"n": n, "tag": "late"}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
    }

    cluster.restart(lost);
    cluster.wait_for_nodes(coordinator, 4).await;
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    for at in 0..cluster.nodes.len() {
        assert_eq!(
            cluster.get(at, "/logs/_count").await["count"],
            15,
            "on {}",
            cluster.nodes[at].name
        );
    }
    // Every copy holds every document once the replicas are searchable.
    cluster
        .wait(coordinator, "/_cat/shards?format=json", |rows| {
            rows.as_array().is_some_and(|rows| {
                let docs = |kind: &str| -> u64 {
                    rows.iter()
                        .filter(|row| row["prirep"] == kind)
                        .filter_map(|row| row["docs"].as_str()?.parse::<u64>().ok())
                        .sum()
                };
                docs("p") == 15 && docs("r") == 15
            })
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replica_larger_than_one_recovery_part_gets_every_document() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(r#"{"settings":{"number_of_shards":1,"number_of_replicas":0},
        "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"},"text":{"type":"keyword","index":false}}}}"#).await;
    // 120 documents of 100 KB: 12 MB, more than one 8 MB part of a copy.
    let filler = "x".repeat(100 * 1024);
    let mut lines = Vec::new();
    for n in 10..130 {
        lines.push(json!({"index": {"_index": "logs", "_id": n.to_string()}}).to_string());
        lines.push(json!({"n": n, "text": filler}).to_string());
    }
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&(lines.join("\n") + "\n")),
        )
        .await;
    assert_eq!(
        (status, &bulk["errors"]),
        (StatusCode::OK, &json!(false)),
        "{bulk}"
    );

    let (status, set) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/logs/_settings",
            Some(r#"{"index":{"number_of_replicas":1}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    let counted = cluster
        .get(coordinator, "/logs/_count?preference=_replica")
        .await;
    assert_eq!(
        (&counted["count"], &counted["_shards"]["failed"]),
        (&json!(130), &json!(0)),
        "{counted}"
    );
}

/// The node names holding a copy of `logs`, one entry per copy, sorted.
async fn copies_by_node(cluster: &Cluster, at: usize) -> Vec<String> {
    let rows = cluster.get(at, "/_cat/shards/logs?format=json").await;
    let mut nodes: Vec<String> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            Some(format!(
                "{}{}",
                row["shard"].as_str()?,
                row["node"].as_str()?
            ))
        })
        .collect();
    nodes.sort();
    nodes
}

#[tokio::test(flavor = "multi_thread")]
async fn replicas_wait_for_a_node_that_left_and_it_gets_them_back() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(WAITING).await;
    let before = copies_by_node(&cluster, coordinator).await;
    let lost = cluster.follower().await;
    let lost_name = cluster.nodes[lost].name.clone();
    let held = before
        .iter()
        .filter(|copy| copy.ends_with(&lost_name))
        .count();
    assert!(held > 0, "{before:?}");
    let shards = cluster
        .get(coordinator, "/_cat/shards/logs?format=json")
        .await;
    let held_replicas = shards
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["prirep"] == "r" && row["node"] == lost_name.as_str())
        .count();

    cluster.stop(lost).await;
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["number_of_nodes"] == 3 && health["active_primary_shards"] == 3
        })
        .await;
    assert_eq!(health["status"], "yellow", "{health}");
    assert_eq!(health["delayed_unassigned_shards"], held, "{health}");
    assert_eq!(health["unassigned_shards"], held, "{health}");
    let away: Vec<String> = copies_by_node(&cluster, coordinator).await;
    assert_eq!(
        away.len(),
        6 - held,
        "no copy moved to another node: {away:?}"
    );
    assert_eq!(delayed_in_state(&cluster, coordinator).await, held);
    write_while_away(&cluster, coordinator).await;

    let caught_up_before = catch_ups(&cluster);
    cluster.restart(lost);
    cluster.wait_for_nodes(coordinator, 4).await;
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    let after = copies_by_node(&cluster, coordinator).await;
    assert_eq!(
        after
            .iter()
            .filter(|copy| copy.ends_with(&lost_name))
            .count(),
        held,
        "{after:?}"
    );
    // The returning copies were caught up with the write, the delete and the update they missed.
    assert_eq!(cluster.get(coordinator, "/logs/_count").await["count"], 10);
    let on_replicas = cluster
        .wait(
            coordinator,
            "/logs/_search?preference=_replica&q=tag:changed%20OR%20tag:away&size=0",
            |found| found["hits"]["total"]["value"] == 2,
        )
        .await;
    assert_eq!(on_replicas["_shards"]["failed"], 0, "{on_replicas}");
    assert_eq!(
        cluster
            .get(coordinator, "/logs/_count?preference=_replica")
            .await["count"],
        10
    );
    // The replicas the node held are caught up; a primary it held handed over, so its copy is of an older term and is
    // copied whole.
    assert_eq!(catch_ups(&cluster) - caught_up_before, held_replicas);
    assert_eq!(
        recovered_from_peers(&cluster, coordinator, &lost_name).await,
        held
    );
}

/// How many copies of `logs` on node `name` `_recovery` reports recovered, from a peer on another node.
async fn recovered_from_peers(cluster: &Cluster, at: usize, name: &str) -> usize {
    let recovery = cluster.get(at, "/logs/_recovery").await;
    let shards = recovery["logs"]["shards"].as_array().unwrap();
    let on_node: Vec<_> = shards
        .iter()
        .filter(|copy| copy["target"]["name"] == name)
        .collect();
    for copy in &on_node {
        assert_eq!(copy["type"], "PEER", "{recovery}");
        assert_eq!(copy["stage"], "DONE", "{recovery}");
        assert_eq!(copy["primary"], false, "{recovery}");
        assert_ne!(copy["source"]["name"], name, "{recovery}");
    }
    let active = cluster.get(at, "/logs/_recovery?active_only=true").await;
    assert_eq!(active, json!({}), "nothing is recovering any more");
    on_node.len()
}

/// The copies of `logs` the cluster state shows unassigned and delayed because their node left.
async fn delayed_in_state(cluster: &Cluster, at: usize) -> usize {
    let state = cluster.get(at, "/_cluster/state/routing_table/logs").await;
    state["routing_table"]["indices"]["logs"]["shards"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|copies| copies.as_array().unwrap())
        .filter(|copy| copy["unassigned_info"]["delayed"] == true)
        .filter(|copy| copy["unassigned_info"]["reason"] == "NODE_LEFT")
        .count()
}

/// Adds document 20, deletes document 1 and changes document 2 of `logs` through node `at`.
async fn write_while_away(cluster: &Cluster, at: usize) {
    let (status, written) = cluster
        .call(
            at,
            Method::PUT,
            "/logs/_doc/20?refresh=true",
            Some(&json!({"n": 20, "tag": "away"}).to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    let (status, deleted) = cluster
        .call(at, Method::DELETE, "/logs/_doc/1?refresh=true", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    let (status, updated) = cluster
        .call(
            at,
            Method::PUT,
            "/logs/_doc/2?refresh=true",
            Some(&json!({"n": 2, "tag": "changed"}).to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
}

/// How many times a primary caught a replica up, by the nodes' logs.
fn catch_ups(cluster: &Cluster) -> usize {
    cluster
        .nodes
        .iter()
        .filter_map(|node| std::fs::read_to_string(node.data_dir.with_extension("log")).ok())
        .map(|log| log.matches("caught up [").count())
        .sum()
}
