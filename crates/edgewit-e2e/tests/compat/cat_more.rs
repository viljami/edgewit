//! The `_cat` APIs besides `indices`: `count`, `aliases`, `shards`, `health` and `nodes`, as JSON and as text.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>
//!
//! Other tests' indices may exist on the shared server, so only this test's own indices are asserted.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    response::get,
};

/// A fresh index of `shards` shards and `replicas` replicas holding `docs` documents, refreshed.
async fn index_with(prefix: &str, shards: u32, replicas: u32, docs: u32) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": replicas},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = (0..docs)
        .map(|id| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"n\":{id}}}\n"))
        .collect::<Vec<_>>()
        .concat();
    if docs > 0 {
        let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
        assert_eq!(answer["errors"], false, "{answer}");
    }
    name
}

async fn text(path: &str) -> String {
    let response = get(path).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    response.text().await.unwrap()
}

#[tokio::test]
async fn cat_count_counts_an_index_or_an_alias() {
    let name = index_with("cat-count", 1, 0, 3).await;
    ok("PUT", &format!("/{name}/_alias/{name}-alias"), None).await;

    let rows = ok("GET", &format!("/_cat/count/{name}?format=json"), None).await;
    let by_alias = text(&format!("/_cat/count/{name}-alias?h=count")).await;
    let with_header = text(&format!("/_cat/count/{name}?v&h=count")).await;

    delete_index_quietly(&name).await;
    let [row] = rows.as_array().expect("array").as_slice() else {
        panic!("one row expected: {rows}");
    };
    let mut keys: Vec<&String> = row.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["count", "epoch", "timestamp"], "{row}");
    assert_eq!(row["count"], "3", "{row}");
    assert!(
        row["epoch"].as_str().unwrap().parse::<u64>().is_ok(),
        "{row}"
    );
    assert_eq!(by_alias, "3\n");
    assert_eq!(with_header, "count\n3\n");
}

#[tokio::test]
async fn cat_aliases_lists_an_alias_and_its_filter() {
    let name = index_with("cat-aliases", 1, 0, 0).await;
    let alias = format!("{name}-only");
    let actions = json!({"actions": [
        {"add": {"index": name, "alias": alias, "filter": {"term": {"n": 1}}}},
        {"add": {"index": name, "alias": format!("{name}-write"), "is_write_index": true}},
    ]});
    ok("POST", "/_aliases", Some(&actions.to_string())).await;

    let rows = ok("GET", &format!("/_cat/aliases/{name}-*?format=json"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        rows,
        json!([
            {"alias": alias, "index": name, "filter": "*", "routing.index": "-", "routing.search": "-",
             "is_write_index": "-"},
            {"alias": format!("{name}-write"), "index": name, "filter": "-", "routing.index": "-",
             "routing.search": "-", "is_write_index": "true"},
        ])
    );
}

#[tokio::test]
async fn cat_shards_lists_each_primary_started_and_each_replica_unassigned() {
    let name = index_with("cat-shards", 2, 1, 10).await;

    let rows = ok("GET", &format!("/_cat/shards/{name}?format=json"), None).await;

    delete_index_quietly(&name).await;
    let mut seen: Vec<(String, String, String, Value)> = rows
        .as_array()
        .expect("array")
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
            (
                text("shard"),
                text("prirep"),
                text("state"),
                row["docs"].clone(),
            )
        })
        .collect();
    seen.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    // OpenSearch's routing hash puts documents 0 to 9 on shards 0 and 1 in these numbers.
    assert_eq!(
        seen,
        [
            (
                "0".to_owned(),
                "p".to_owned(),
                "STARTED".to_owned(),
                json!("7")
            ),
            (
                "0".to_owned(),
                "r".to_owned(),
                "UNASSIGNED".to_owned(),
                Value::Null
            ),
            (
                "1".to_owned(),
                "p".to_owned(),
                "STARTED".to_owned(),
                json!("3")
            ),
            (
                "1".to_owned(),
                "r".to_owned(),
                "UNASSIGNED".to_owned(),
                Value::Null
            ),
        ]
    );
}

#[tokio::test]
async fn cat_health_and_nodes_describe_one_node() {
    let health = ok("GET", "/_cat/health?format=json", None).await;
    let nodes = ok(
        "GET",
        "/_cat/nodes?format=json&h=node.role,node.roles,cluster_manager",
        None,
    )
    .await;

    let [health] = health.as_array().expect("array").as_slice() else {
        panic!("one row expected: {health}");
    };
    let mut keys: Vec<&String> = health.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "active_shards_percent",
            "cluster",
            "discovered_cluster_manager",
            "epoch",
            "init",
            "max_task_wait_time",
            "node.data",
            "node.total",
            "pending_tasks",
            "pri",
            "relo",
            "shards",
            "status",
            "timestamp",
            "unassign",
        ],
        "{health}"
    );
    assert_eq!(health["node.total"], "1", "{health}");
    assert_eq!(health["discovered_cluster_manager"], "true", "{health}");
    assert_eq!(
        nodes,
        json!([{
            "node.role": "dimr",
            "node.roles": "cluster_manager,data,ingest,remote_cluster_client",
            "cluster_manager": "*",
        }])
    );
}
