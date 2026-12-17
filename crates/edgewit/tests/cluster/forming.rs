//! Forming a cluster, losing a data node and electing a new manager.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS, SEARCH, ten_documents};

#[tokio::test(flavor = "multi_thread")]
async fn a_cluster_forms_and_every_node_answers_for_all_shards() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");

    let (status, created) = cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&ten_documents()),
        )
        .await;
    assert_eq!(
        (status, &bulk["errors"]),
        (StatusCode::OK, &json!(false)),
        "{bulk}"
    );
    let ids: Vec<&Value> = bulk["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["index"]["_id"])
        .collect();
    assert_eq!(
        ids,
        (0..10)
            .map(|n| json!(n.to_string()))
            .collect::<Vec<_>>()
            .iter()
            .collect::<Vec<_>>()
    );

    for at in 0..cluster.nodes.len() {
        assert_eq!(cluster.get(at, "/logs/_count").await["count"], 10);
        let (status, found) = cluster
            .call(at, Method::POST, "/logs/_search", Some(SEARCH))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found["hits"]["total"]["value"], 10);
        assert_eq!(
            found["_shards"],
            json!({"total": 3, "successful": 3, "skipped": 0, "failed": 0})
        );
        let top: Vec<&Value> = found["hits"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| &hit["_id"])
            .collect();
        assert_eq!(top, [&json!("9"), &json!("8"), &json!("7")]);
        assert_eq!(found["aggregations"]["sum"]["value"], 45.0);
        let buckets = &found["aggregations"]["tags"]["buckets"];
        assert_eq!(buckets[0], json!({"key": "t0", "doc_count": 4}));
        assert_eq!(cluster.get(at, "/logs/_doc/7").await["_source"]["n"], 7);
    }

    let shards = cluster.get(0, "/_cat/shards?format=json").await;
    let nodes: std::collections::BTreeSet<&str> = shards
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["node"].as_str())
        .collect();
    assert_eq!(
        nodes.into_iter().collect::<Vec<_>>(),
        ["n1", "n2", "n3"],
        "{shards}"
    );
    let health = cluster.get(coordinator, "/_cluster/health").await;
    assert_eq!(
        (
            &health["status"],
            &health["number_of_nodes"],
            &health["number_of_data_nodes"]
        ),
        (&json!("green"), &json!(4), &json!(3))
    );
    assert_eq!(
        cluster.get(coordinator, "/logs/_mapping").await["logs"]["mappings"]["properties"]["n"]["type"],
        "long"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_data_node_turns_the_cluster_red_until_it_returns_with_its_documents() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&ten_documents()),
        )
        .await;
    let manager = cluster.manager(coordinator).await;
    let lost = ["n1", "n2", "n3"]
        .into_iter()
        .find(|name| *name != manager)
        .unwrap();
    let lost = cluster.node(lost);

    cluster.stop(lost).await;
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "red"
        })
        .await;
    assert_eq!(
        (&health["number_of_nodes"], &health["unassigned_shards"]),
        (&json!(3), &json!(1))
    );
    let counted = cluster.get(coordinator, "/logs/_count").await;
    assert_eq!(counted["_shards"]["failed"], 1, "{counted}");

    cluster.restart(lost);
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    for at in 0..cluster.nodes.len() {
        // Each node learns that the lost node is back from the cluster state it applies, a moment apart.
        cluster
            .wait(at, "/_cluster/health", |health| health["status"] == "green")
            .await;
        assert_eq!(
            cluster.get(at, "/logs/_count").await["count"],
            10,
            "on {}",
            cluster.nodes[at].name
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_manager_is_elected_and_keeps_the_metadata() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    let first = cluster.manager(coordinator).await;
    let first = cluster.node(&first);

    cluster.stop(first).await;
    cluster
        .wait(
            coordinator,
            "/_cat/nodes?format=json&h=name,cluster_manager",
            |nodes| {
                nodes.as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row["cluster_manager"] == "*"
                            && row["name"] != cluster.nodes[first].name.as_str()
                    })
                })
            },
        )
        .await;
    let (status, created) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/after",
            Some(r#"{"settings":{"number_of_shards":2,"number_of_replicas":0}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");

    cluster.restart(first);
    cluster.wait_for_nodes(coordinator, 4).await;
    let indices = cluster
        .wait(first, "/_cat/indices?format=json&h=index", |rows| {
            rows.as_array().is_some_and(|rows| rows.len() == 2)
        })
        .await;
    assert_eq!(indices, json!([{"index": "after"}, {"index": "logs"}]));
}
