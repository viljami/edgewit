//! Synonyms sets in a cluster (ADR 0161): any node takes a change, and the next search on every node reads it.

use http::{Method, StatusCode};
use serde_json::Value;

use super::Cluster;

const INDEX: &str = r#"{
    "settings": {
        "number_of_shards": 3,
        "number_of_replicas": 1,
        "analysis": {
            "filter": {"words": {"type": "synonym_graph", "synonyms_set": "shop"}},
            "analyzer": {"find": {"tokenizer": "standard", "filter": ["words"]}}
        }
    },
    "mappings": {"properties": {"t": {"type": "text", "search_analyzer": "find"}}}
}"#;

async fn ok(cluster: &Cluster, at: usize, request: &str, body: Option<&str>) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let method = Method::from_bytes(method.as_bytes()).expect("a method");
    let (status, answer) = cluster.call(at, method, path, body).await;
    assert!(status.is_success(), "{request}: {answer}");
    answer
}

/// How many documents each node finds for `words`.
async fn counts(cluster: &Cluster, words: &str) -> Vec<Value> {
    let query = format!(r#"{{"query": {{"match": {{"t": "{words}"}}}}}}"#);
    let mut counts = Vec::new();
    for at in 0..cluster.nodes.len() {
        let answer = ok(cluster, at, "POST /products/_count", Some(&query)).await;
        counts.push(answer["count"].clone());
    }
    counts
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_searches_with_a_change_from_any_node() {
    let cluster = Cluster::start().await;
    let (coordinator, follower) = (cluster.node("c1"), cluster.follower().await);
    let set = r#"{"synonyms_set": [{"id": "tv", "synonyms": "tv, television"}]}"#;
    ok(&cluster, coordinator, "PUT /_synonyms/shop", Some(set)).await;
    ok(&cluster, follower, "PUT /products", Some(INDEX)).await;
    for id in 0..6 {
        let request = format!("PUT /products/_doc/{id}?refresh=true");
        let document = Some(r#"{"t": "a television"}"#);
        ok(&cluster, coordinator, &request, document).await;
    }
    assert_eq!(counts(&cluster, "tv").await, [6, 6, 6, 6]);

    let rule = Some(r#"{"synonyms": "telly, television"}"#);
    let answer = ok(&cluster, follower, "PUT /_synonyms/shop/tv", rule).await;

    assert_eq!(answer["result"], "updated");
    assert_eq!(counts(&cluster, "telly").await, [6, 6, 6, 6]);
    assert_eq!(counts(&cluster, "tv").await, [0, 0, 0, 0]);
    for at in 0..cluster.nodes.len() {
        let rule = ok(&cluster, at, "GET /_synonyms/shop/tv", None).await;
        assert_eq!(rule["synonyms"], "telly, television", "node {at}");
    }
    let (status, _) = cluster
        .call(coordinator, Method::DELETE, "/_synonyms/shop", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
