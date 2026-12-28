//! What a cluster answers as one node does, whichever node is asked: the coordinating node `c1` holds no shards, so
//! every answer comes from the others.

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Cluster, LOGS, REPLICATED};

async fn post(cluster: &Cluster, at: usize, path: &str, body: &Value) -> Value {
    let (status, answer) = cluster
        .call(at, Method::POST, path, Some(&body.to_string()))
        .await;
    assert!(status.is_success(), "{path} -> {answer}");
    answer
}

/// Two indices with the same twelve texts of different lengths: `spread` over three shards and `whole` in one.
async fn texts(cluster: &Cluster, at: usize) {
    for (name, shards) in [("spread", 3), ("whole", 1)] {
        let index = json!({
            "settings": {"number_of_shards": shards, "number_of_replicas": 0},
            "mappings": {"properties": {"t": {"type": "text"}, "n": {"type": "long"}}}
        });
        let (status, created) = cluster
            .call(
                at,
                Method::PUT,
                &format!("/{name}"),
                Some(&index.to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        for n in 0..12_usize {
            let text = format!("fox {}", "and the dog ".repeat(n % 4));
            let path = format!("/{name}/_doc/{n}?refresh=true");
            post(cluster, at, &path, &json!({"t": text, "n": n})).await;
        }
    }
}

/// Each hit's id and score, by id.
fn scores(answer: &Value) -> Vec<(String, u64)> {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let mut scores: Vec<(String, u64)> = hits
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().expect("id").to_owned();
            (id, hit["_score"].as_f64().expect("score").to_bits())
        })
        .collect();
    scores.sort();
    scores
}

#[tokio::test(flavor = "multi_thread")]
async fn dfs_scores_over_the_nodes_as_one_shard_does() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    texts(&cluster, at).await;
    let body = json!({"size": 20, "query": {"match": {"t": "fox dog"}}});

    let whole = post(&cluster, at, "/whole/_search", &body).await;
    let apart = post(&cluster, at, "/spread/_search", &body).await;
    let dfs = "/spread/_search?search_type=dfs_query_then_fetch";
    let summed = post(&cluster, at, dfs, &body).await;

    assert_eq!(scores(&whole).len(), 12, "{whole}");
    assert_ne!(scores(&apart), scores(&whole), "{apart}");
    assert_eq!(scores(&summed), scores(&whole), "{summed}");
}

#[rstest]
#[case::fields("_source=n", json!({"n": 9}))]
#[case::excluded("_source_excludes=tag", json!({"n": 9}))]
#[case::none("_source=false", Value::Null)]
#[tokio::test(flavor = "multi_thread")]
async fn the_source_asked_for_in_the_url_is_what_the_hits_show(
    #[case] asked: &str,
    #[case] shown: Value,
) {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;

    let path = format!("/logs/_search?size=1&sort=n:desc&{asked}");
    let answer = cluster.get(at, &path).await;

    assert_eq!(answer["hits"]["hits"][0]["_source"], shown, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_best_hits_of_a_bucket_are_scored_again() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    texts(&cluster, at).await;
    let body = json!({
        "size": 0,
        "query": {"match": {"t": "fox"}},
        "rescore": {"window_size": 20, "query": {
            "rescore_query": {"constant_score": {"filter": {"term": {"n": 7}}, "boost": 100}}
        }},
        "aggs": {"best": {"top_hits": {"size": 1}}}
    });

    let answer = post(&cluster, at, "/spread/_search", &body).await;

    let best = &answer["aggregations"]["best"]["hits"]["hits"][0];
    assert_eq!(best["_id"], "7", "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_is_validated_on_an_index_that_blocks_reads() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let block = json!({"index.blocks.read": true}).to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/logs/_settings", Some(&block))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let valid = cluster.get(at, "/logs/_validate/query?q=n:1").await;
    let (searched, _) = cluster.call(at, Method::GET, "/logs/_search", None).await;

    assert_eq!(valid["valid"], true, "{valid}");
    assert_eq!(searched, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_health_of_an_index_leaves_the_others_out() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let far = r#"{"settings":{"number_of_shards":1,"number_of_replicas":9}}"#;
    let (status, made) = cluster.call(at, Method::PUT, "/far", Some(far)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let green = "/_cluster/health/logs?wait_for_status=green&timeout=30s";
    let logs = cluster.get(at, green).await;
    let all = cluster.get(at, "/_cluster/health").await;

    assert_eq!(
        (
            &logs["status"],
            &logs["active_primary_shards"],
            &logs["active_shards"]
        ),
        (&json!("green"), &json!(3), &json!(6)),
        "{logs}"
    );
    assert_eq!(
        (&all["status"], &all["active_primary_shards"]),
        (&json!("yellow"), &json!(4)),
        "{all}"
    );
}

/// The rows of a `_cat` table, as text, in order.
async fn rows(cluster: &Cluster, at: usize, path: &str) -> Vec<String> {
    let table = cluster.get(at, path).await;
    let rows = table.as_array().expect("rows").iter();
    let mut rows: Vec<String> = rows.map(Value::to_string).collect();
    rows.sort();
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn cat_segments_and_recovery_list_every_copy_on_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let data = cluster.node("n1");

    let segments = "/_cat/segments/logs?format=json&h=shard,prirep,ip,docs.count";
    let from_here = rows(&cluster, at, segments).await;
    assert_eq!(rows(&cluster, data, segments).await, from_here);
    for copy in ["p", "r"] {
        let table = cluster.get(at, segments).await;
        let of_copy = table.as_array().expect("rows").iter();
        let docs = of_copy
            .filter(|row| row["prirep"] == copy)
            .map(|row| row["docs.count"].as_str().expect("a count"))
            .map(|count| count.parse::<u64>().expect("a number"));
        assert_eq!(docs.sum::<u64>(), 10, "{copy}: {table}");
    }

    let recovery = "/_cat/recovery/logs?format=json&h=shard,type,stage,source_node,target_node";
    let from_here = rows(&cluster, at, recovery).await;
    assert_eq!(rows(&cluster, data, recovery).await, from_here);
    let table = cluster.get(at, recovery).await;
    let copies = table.as_array().expect("rows");
    let peers = copies.iter().filter(|row| row["type"] == "peer");
    let mut shards: Vec<&str> = peers
        .inspect(|row| assert_ne!(row["source_node"], row["target_node"], "{row}"))
        .map(|row| row["shard"].as_str().expect("a number"))
        .collect();
    shards.sort_unstable();
    assert_eq!(copies.len(), 6, "{table}");
    assert_eq!(shards, ["0", "1", "2"], "{table}");
}
