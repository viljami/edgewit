//! APIs that span the cluster: `_mget`, `_stats`, `_nodes/stats`, ISM, and taking a node out of the voting
//! configuration before it leaves for good.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS, REPLICATED};

#[tokio::test(flavor = "multi_thread")]
async fn mget_and_stats_cover_every_node() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;

    let (status, found) = cluster
        .call(
            coordinator,
            Method::POST,
            "/logs/_mget",
            Some(r#"{"ids":["9","0","missing","4","1","8","2","7","3","6","5"]}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let ids: Vec<(&Value, &Value)> = found["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|doc| (&doc["_id"], &doc["found"]))
        .collect();
    assert_eq!(ids.len(), 11);
    assert_eq!(ids[0], (&json!("9"), &json!(true)));
    assert_eq!(ids[2], (&json!("missing"), &json!(false)));
    assert_eq!(found["docs"][3]["_source"]["n"], 4);
    assert_eq!(
        ids.iter()
            .filter(|(_, found)| **found == json!(true))
            .count(),
        10
    );

    // Numbers are ids too, and an id that cannot be read keeps no other document back.
    let body = r#"{"docs":[{"_id":0},{"_id":1},{"_id":[2]},{"_id":""},{"_id":3},{"_id":4}]}"#;
    let (_, answer) = cluster
        .call(coordinator, Method::POST, "/logs/_mget", Some(body))
        .await;
    let docs = answer["docs"].as_array().unwrap().iter();
    let found: Vec<bool> = docs.map(|doc| doc["found"] == true).collect();
    assert_eq!(found, [true, true, true, false, true, true], "{answer}");

    let index = cluster.get(coordinator, "/logs/_stats/docs").await;
    assert_eq!(
        index["indices"]["logs"]["primaries"]["docs"]["count"], 10,
        "{index}"
    );
    assert_eq!(index["_shards"]["successful"], 3, "{index}");

    let nodes = cluster.get(coordinator, "/_nodes/stats/indices/docs").await;
    assert_eq!(nodes["_nodes"]["total"], 4, "{nodes}");
    let docs: u64 = nodes["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|node| node["indices"]["docs"]["count"].as_u64())
        .sum();
    assert_eq!(docs, 10, "{nodes}");
    let some = cluster.get(coordinator, "/_nodes/n1,n2/stats/fs").await;
    let mut names: Vec<&str> = some["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|node| node["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["n1", "n2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ism_moves_an_index_by_its_documents_on_every_node() {
    let cluster = Cluster::start_with(|_| {
        vec![("EDGEWIT_ISM__JOB_INTERVAL_SECS".to_owned(), "1".to_owned())]
    })
    .await;
    let coordinator = cluster.node("c1");
    let policy = json!({"policy": {
        "description": "drop when full", "default_state": "hot",
        "states": [
            {"name": "hot", "actions": [], "transitions": [{"state_name": "gone", "conditions": {"min_doc_count": 10}}]},
            {"name": "gone", "actions": [{"delete": {}}], "transitions": []}
        ],
        "ism_template": [{"index_patterns": ["logs"], "priority": 1}]
    }});
    let (status, created) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/_plugins/_ism/policies/drop",
            Some(&policy.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    cluster.logs(LOGS).await;
    // The documents are spread over three nodes: the manager counts all of them.
    cluster
        .wait(coordinator, "/_cat/indices?format=json", |rows| {
            rows.as_array().is_some_and(Vec::is_empty)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_excluded_node_that_leaves_is_removed_and_its_replicas_rebuilt() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(REPLICATED).await;
    let leaving = cluster.follower().await;
    let name = cluster.nodes[leaving].name.clone();

    let (status, _) = cluster
        .call(
            coordinator,
            Method::POST,
            &format!("/_cluster/voting_config_exclusions?node_names={name}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    cluster.stop(leaving).await;
    cluster.wait_for_nodes(coordinator, 3).await;
    let (status, cleared) = cluster
        .call(
            coordinator,
            Method::DELETE,
            "/_cluster/voting_config_exclusions",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");

    let nodes = cluster
        .get(coordinator, "/_cat/nodes?format=json&h=name")
        .await;
    assert!(
        nodes
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["name"] != name.as_str()),
        "{nodes}"
    );
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green" && health["active_shards"] == 6
        })
        .await;
    assert_eq!(cluster.get(coordinator, "/logs/_count").await["count"], 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_holding_the_only_copy_of_a_shard_is_not_removed() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let leaving = cluster.follower().await;
    let name = cluster.nodes[leaving].name.clone();
    cluster
        .call(
            coordinator,
            Method::POST,
            &format!("/_cluster/voting_config_exclusions?node_names={name}"),
            None,
        )
        .await;
    cluster.stop(leaving).await;
    cluster.wait_for_nodes(coordinator, 3).await;

    let (status, refused) = cluster
        .call(
            coordinator,
            Method::DELETE,
            "/_cluster/voting_config_exclusions",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert!(
        refused["error"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("only copy")),
        "{refused}"
    );
}
