//! `top_hits` under `nested` and in a sample (ADR 0357), asked through a node that holds no shards.

use http::Method;
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

async fn index(cluster: &Cluster, shards: usize, mappings: &Value, documents: &[Value]) {
    let at = cluster.node("c1");
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0}, "mappings": mappings
    });
    let mut requests = vec![(Method::PUT, "/items".to_owned(), body.to_string())];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/items/_doc/{id}");
        requests.push((Method::PUT, path, document.to_string()));
    }
    for (method, path, body) in requests {
        let (status, answer) = cluster.call(at, method, &path, Some(&body)).await;
        assert!(status.is_success(), "{path} -> {answer}");
    }
    let refresh = cluster
        .call(at, Method::POST, "/items/_refresh", None)
        .await;
    assert!(refresh.0.is_success(), "{}", refresh.1);
}

async fn aggregation(cluster: &Cluster, query: &Value, agg: &Value) -> Value {
    let body = json!({"size": 0, "query": query, "aggs": {"a": agg}}).to_string();
    let at = cluster.node("c1");
    let (_, mut answer) = cluster
        .call(at, Method::POST, "/items/_search", Some(&body))
        .await;
    answer["aggregations"]["a"].take()
}

/// The other half of `aggs::tests::listed` in the core and of the compat test `best_objects`.
#[rstest]
#[case::of_documents(include_str!("../../../edgewit-core/src/aggs/tests/best_objects.json"))]
#[case::of_objects(include_str!("../../../edgewit-core/src/aggs/tests/found_objects.json"))]
#[tokio::test(flavor = "multi_thread")]
async fn another_node_shows_what_opensearch_does(#[case] list: &str) {
    let list: Value = serde_json::from_str(list).unwrap();
    let cluster = Cluster::start().await;
    let documents = list["documents"].as_array().unwrap();
    index(&cluster, 1, &list["mappings"], documents).await;
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        // Errors are texts, which the other two compare.
        if case[1].is_object() {
            let found = aggregation(&cluster, &list["query"], &case[0]).await;
            if found != case[1] {
                others.push(format!("{}\n  {}\n  {found}", case[0], case[1]));
            }
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_best_come_from_every_shard() {
    let cluster = Cluster::start().await;
    let mappings = json!({"properties": {
        "n": {"type": "long"}, "r": {"type": "nested", "properties": {"s": {"type": "long"}}}
    }});
    let documents: Vec<Value> = (0..12)
        .map(|n| json!({"n": n, "r": [{"s": n * 7 % 12}, {"s": 100 - n}]}))
        .collect();
    index(&cluster, 3, &mappings, &documents).await;
    let all = json!({"match_all": {}});
    let best = |sort: Value| json!({"best": {"top_hits": {"size": 5, "sort": [sort]}}});
    let sorts = |answer: &Value| -> Vec<Value> {
        let hits = answer["best"]["hits"]["hits"].as_array().unwrap();
        hits.iter().map(|hit| hit["sort"][0].clone()).collect()
    };

    let objects = json!({"nested": {"path": "r"}, "aggs": best(json!({"r.s": "desc"}))});
    let found = aggregation(&cluster, &all, &objects).await;
    assert_eq!(sorts(&found), [100, 99, 98, 97, 96], "{found}");
    assert_eq!(found["best"]["hits"]["total"]["value"], 24, "{found}");

    let sample = json!({"sampler": {"shard_size": 50}, "aggs": best(json!({"n": "asc"}))});
    let found = aggregation(&cluster, &all, &sample).await;
    assert_eq!(sorts(&found), [0, 1, 2, 3, 4], "{found}");
    assert_eq!(found["best"]["hits"]["total"]["value"], 12, "{found}");
    assert_eq!(found.as_object().unwrap().len(), 2, "{found}");
}
