//! The counters of shards that are on several nodes (ADR 0465).

use http::Method;
use serde_json::{Value, json};

use super::Cluster;

const BODY: &str =
    r#"{"settings": {"number_of_shards": 3, "number_of_replicas": 1, "refresh_interval": "-1"}}"#;

/// `column` of each of `rows`, as a number.
fn figures(rows: &Value, column: &str) -> Vec<u64> {
    let rows = rows.as_array().unwrap().iter();
    rows.map(|row| row[column].as_str().unwrap_or("0").parse().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_counters_of_all_nodes_are_listed_and_added() {
    let cluster = Cluster::start().await;
    let at = cluster.follower().await;
    let (status, _) = cluster.call(at, Method::PUT, "/logs", Some(BODY)).await;
    assert_eq!(status, 200);
    cluster
        .wait(at, "/_cluster/health/logs", |health| {
            health["status"] == "green"
        })
        .await;
    for id in 0..12 {
        let path = format!("/logs/_doc/{id}");
        let (status, _) = cluster.call(at, Method::PUT, &path, Some("{}")).await;
        assert_eq!(status, 201);
        cluster.get(at, &path).await;
    }

    let answer = cluster.get(at, "/logs/_stats?level=shards").await;
    let (total, primaries) = (&answer["_all"]["total"], &answer["_all"]["primaries"]);
    assert_eq!(primaries["indexing"]["index_total"], 12);
    assert_eq!(total["get"]["total"], 12);
    let shards = answer["indices"]["logs"]["shards"].as_object().unwrap();
    assert_eq!(shards.len(), 3);
    for copies in shards.values() {
        let copies = copies.as_array().unwrap();
        let mut is_primary: Vec<&Value> =
            copies.iter().map(|of| &of["routing"]["primary"]).collect();
        is_primary.sort_by_key(|is| is.as_bool());
        assert_eq!(is_primary, [&json!(false), &json!(true)]);
    }

    let path = "/_cat/shards/logs?format=json&h=prirep,indexing.index_total,get.total";
    let rows = cluster.get(at, path).await;
    assert_eq!(figures(&rows, "get.total").iter().sum::<u64>(), 12);
    assert_eq!(rows.as_array().unwrap().len(), 6);

    let path = "/_cat/indices/logs?format=json&h=pri.indexing.index_total,get.total";
    let row = cluster.get(at, path).await;
    assert_eq!(
        row,
        json!([{"pri.indexing.index_total": "12", "get.total": "12"}])
    );

    let path = "/_cat/nodes?format=json&h=name,pid,disk.total,get.total,indexing.index_total";
    let nodes = cluster.get(at, path).await;
    assert_eq!(figures(&nodes, "get.total").iter().sum::<u64>(), 12);
    assert!(figures(&nodes, "pid").iter().all(|pid| *pid > 0), "{nodes}");
}
