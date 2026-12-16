//! Indices of several shards: documents routed by OpenSearch's hash, searches reduced across every shard,
//! `preference=_shards:…` and `search_type=dfs_query_then_fetch`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCS: u64 = 30;

/// A fresh index of three shards holding documents `0`..`DOCS`, each `{"n": id, "t": "fox"}`, refreshed.
async fn three_shards(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}, "t": {"type": "text"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = (0..DOCS)
        .map(|id| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"n\":{id},\"t\":\"fox\"}}\n"))
        .collect::<Vec<_>>()
        .concat();
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

fn ids(answer: &Value) -> Vec<&str> {
    answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_search_reduces_hits_totals_sorts_and_aggregations_across_shards() {
    let name = three_shards("shards-search").await;
    let body = json!({
        "size": 4,
        "sort": [{"n": "desc"}],
        "aggs": {"sum": {"sum": {"field": "n"}}, "max": {"max": {"field": "n"}}},
    });

    let answer = ok("POST", &format!("/{name}/_search"), Some(&body.to_string())).await;
    let page = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"from":10,"size":3,"sort":[{"n":"asc"}]}"#),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(
        answer["_shards"],
        json!({"total": 3, "successful": 3, "skipped": 0, "failed": 0})
    );
    assert_eq!(
        answer["hits"]["total"],
        json!({"value": DOCS, "relation": "eq"})
    );
    assert_eq!(ids(&answer), ["29", "28", "27", "26"]);
    assert_eq!(answer["aggregations"]["sum"]["value"], 435.0, "{answer}");
    assert_eq!(answer["aggregations"]["max"]["value"], 29.0, "{answer}");
    assert_eq!(ids(&page), ["10", "11", "12"]);
}

#[tokio::test]
async fn every_document_is_found_where_it_was_routed() {
    let name = three_shards("shards-get").await;
    let mut found = 0;
    for id in 0..DOCS {
        let doc = ok("GET", &format!("/{name}/_doc/{id}"), None).await;
        if doc["found"] == true && doc["_source"]["n"] == id {
            found += 1;
        }
    }
    let mget = ok(
        "POST",
        &format!("/{name}/_mget"),
        Some(r#"{"ids":["0","7","13","29"]}"#),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(found, DOCS);
    let mget_found: Vec<&Value> = mget["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|doc| &doc["found"])
        .collect();
    assert_eq!(mget_found, [true, true, true, true]);
}

#[tokio::test]
async fn preference_shards_searches_only_the_named_shards() {
    let name = three_shards("shards-preference").await;
    let count = |shards: &str| {
        let path = format!("/{name}/_count?preference=_shards:{shards}");
        async move { ok("GET", &path, None).await["count"].as_u64().unwrap() }
    };
    let (zero, one, two) = (count("0").await, count("1").await, count("2").await);
    let both = ok(
        "GET",
        &format!("/{name}/_search?preference=_shards:0,1&size=0"),
        None,
    )
    .await;

    delete_index_quietly(&name).await;
    // OpenSearch's routing hash puts documents 0 to 29 on the three shards in these numbers.
    assert_eq!((zero, one, two), (6, 13, 11));
    assert_eq!(both["_shards"]["total"], 2, "{both}");
    assert_eq!(both["hits"]["total"]["value"], zero + one, "{both}");
}

#[tokio::test]
async fn dfs_query_then_fetch_scores_with_statistics_of_every_shard() {
    let name = three_shards("shards-dfs").await;
    let body = r#"{"size":30,"query":{"match":{"t":"fox"}}}"#;

    let dfs = ok(
        "POST",
        &format!("/{name}/_search?search_type=dfs_query_then_fetch"),
        Some(body),
    )
    .await;
    let unknown = refused(
        "POST",
        &format!("/{name}/_search?search_type=scan"),
        Some(body),
    )
    .await;

    delete_index_quietly(&name).await;
    let scores: Vec<f64> = dfs["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["_score"].as_f64().unwrap())
        .collect();
    assert_eq!(scores.len(), 30);
    assert!(
        scores
            .windows(2)
            .all(|pair| pair[0].to_bits() == pair[1].to_bits()),
        "{scores:?}"
    );
    assert_eq!(
        unknown,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "No search type for [scan]".to_owned()
        )
    );
}
