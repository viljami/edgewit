//! Nodes whose disk fails (ADR 0478): a directory stands where a node checks that it can write a file.

use std::{fs, path::PathBuf};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

/// A cluster whose nodes check their disk all the time.
async fn checked() -> Cluster {
    let interval = "EDGEWIT_MONITOR__FS__HEALTH__REFRESH_INTERVAL";
    Cluster::start_with(|_| vec![(interval.to_owned(), "200ms".to_owned())]).await
}

/// Lets the disk of node `at` fail, until the directory that this returns is gone.
fn fail(cluster: &Cluster, at: usize) -> PathBuf {
    let place = cluster.nodes[at].data_dir.join(".edgewit_temp_file");
    // The file of a check may be there for a moment.
    while fs::create_dir_all(place.join("x")).is_err() {}
    place
}

#[tokio::test]
async fn a_node_whose_disk_fails_leaves_until_it_is_well() {
    let cluster = checked().await;
    let c1 = cluster.node("c1");
    cluster.logs(REPLICATED).await;
    let before = cluster.get(c1, "/logs/_count").await["count"].as_u64();

    // The manager, so the cluster also gets another.
    let name = cluster.manager(c1).await;
    let at = cluster.node(&name);
    let place = fail(&cluster, at);
    let gone = |nodes: &Value| {
        let mut rows = nodes.as_array().into_iter().flatten();
        rows.clone().count() == 3 && rows.all(|row| row["name"] != name.as_str())
    };
    cluster.wait(c1, "/_cat/nodes?format=json", gone).await;
    assert_ne!(cluster.manager(c1).await, name);
    let serves = |health: &Value| health["active_primary_shards"] == 3;
    cluster.wait(c1, "/_cluster/health/logs", serves).await;
    let (path, body) = (
        "/logs/_doc/while-away?refresh=true",
        json!({"n": 1}).to_string(),
    );
    let (status, answer) = cluster.call(c1, Method::PUT, path, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    fs::remove_dir_all(place).expect("the disk is well");
    let green = |health: &Value| health["status"] == "green" && health["number_of_nodes"] == 4;
    cluster.wait(c1, "/_cluster/health", green).await;
    let count = cluster.get(at, "/logs/_count").await["count"].as_u64();
    assert_eq!(count, before.map(|count| count + 1));
}

#[tokio::test]
async fn without_the_check_a_node_stays() {
    let cluster = checked().await;
    let c1 = cluster.node("c1");
    let set =
        |value: Value| json!({"persistent": {"monitor.fs.health.enabled": value}}).to_string();
    let (path, off) = ("/_cluster/settings", set(json!(false)));
    let (status, answer) = cluster.call(c1, Method::PUT, path, Some(&off)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let at = cluster.follower().await;
    let _place = fail(&cluster, at);
    tokio::time::sleep(std::time::Duration::from_secs(8)).await;
    let health = cluster.get(c1, "/_cluster/health").await;
    assert_eq!(health["number_of_nodes"], 4);

    let on = set(Value::Null);
    let (status, answer) = cluster.call(c1, Method::PUT, path, Some(&on)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster.wait_for_nodes(c1, 3).await;
}
