//! Replicas: a data node is lost and its shards' replicas take over without losing a write; the node comes back
//! as a replica holding what it missed.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, REPLICATED};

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
