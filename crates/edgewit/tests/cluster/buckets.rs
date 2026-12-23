//! Buckets of places, addresses, rare values and filters over shards on three nodes, and the hits inside them, which the
//! coordinating node searches for with queries of its own.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// 30 visits on three shards: two of three in Helsinki, the others in Turku, and every tenth without a place.
async fn visits(cluster: &Cluster) {
    let mapping = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {
            "ip": {"type": "ip"}, "at": {"type": "geo_point"}, "n": {"type": "long"}, "tag": {"type": "keyword"},
            "when": {"type": "date"},
        }},
    });
    let (status, created) = cluster
        .call(0, Method::PUT, "/visits", Some(&mapping.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = String::new();
    for n in 0..30 {
        let mut visit = json!({"ip": format!("10.0.0.{n}"), "n": n, "tag": format!("t{}", n / 14)});
        visit["when"] = format!("2026-01-0{}T{:02}:00:00Z", 1 + n / 24, n % 24).into();
        if n % 10 > 0 {
            let place = if n % 3 == 0 {
                "60.45,22.27"
            } else {
                "60.17,24.94"
            };
            visit["at"] = place.into();
        }
        let action = json!({"index": {"_id": n.to_string()}});
        lines.extend([action.to_string(), visit.to_string()].map(|line| line + "\n"));
    }
    let (_, written) = cluster
        .call(0, Method::POST, "/visits/_bulk?refresh=true", Some(&lines))
        .await;
    assert_eq!(written["errors"], false, "{written}");
}

#[tokio::test(flavor = "multi_thread")]
async fn buckets_and_their_hits_come_from_every_node() {
    let cluster = Cluster::start().await;
    visits(&cluster).await;
    let best =
        json!({"best": {"top_hits": {"size": 1, "sort": [{"n": "desc"}], "_source": false}}});
    let body = json!({"size": 0, "aggs": {
        "blocks": {"ip_range": {"field": "ip", "ranges": [{"mask": "10.0.0.0/28"}, {"from": "10.0.0.16"}]}, "aggs": best},
        "rings": {
            "geo_distance": {
                "field": "at", "origin": "60.17,24.94", "unit": "km", "missing": "60.17,24.94",
                "ranges": [{"from": 100}, {"to": 100}],
            },
            "aggs": best,
        },
        "cells": {"geohash_grid": {"field": "at", "precision": 3}, "aggs": best},
        "tiles": {"geotile_grid": {"field": "at", "size": 1}, "aggs": best},
        "rare": {"rare_terms": {"field": "tag", "max_doc_count": 5}, "aggs": best},
        "days": {"auto_date_histogram": {"field": "when", "buckets": 2}, "aggs": best},
        "shared": {
            "adjacency_matrix": {"filters": {"low": {"range": {"n": {"lt": 15}}}, "t1": {"term": {"tag": "t1"}}}},
            "aggs": best,
        },
    }});

    let (status, found) = cluster
        .call(0, Method::POST, "/visits/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    let buckets = |name: &str| -> Vec<Value> {
        let buckets = found["aggregations"][name]["buckets"].as_array();
        let row = |bucket: &Value| {
            let hits = &bucket["best"]["hits"];
            json!([
                bucket["key"],
                bucket["doc_count"],
                hits["total"]["value"],
                hits["hits"][0]["_id"]
            ])
        };
        buckets.expect("buckets").iter().map(row).collect()
    };
    let expected = [
        (
            "blocks",
            json!([["10.0.0.0/28", 16, 16, "15"], ["10.0.0.16-*", 14, 14, "29"]]),
        ),
        (
            "rings",
            json!([["100.0-*", 9, 9, "27"], ["*-100.0", 21, 21, "29"]]),
        ),
        ("cells", json!([["ud9", 18, 18, "29"], ["u6x", 9, 9, "27"]])),
        ("tiles", json!([["7/72/37", 18, 18, "29"]])),
        (
            "days",
            json!([
                [1_767_225_600_000_i64, 24, 24, "23"],
                [1_767_312_000_000_i64, 6, 6, "29"]
            ]),
        ),
        ("rare", json!([["t2", 2, 2, "29"]])),
        (
            "shared",
            json!([
                ["low", 15, 15, "14"],
                ["low&t1", 1, 1, "14"],
                ["t1", 14, 14, "27"]
            ]),
        ),
    ];
    for (name, rows) in expected {
        assert_eq!(json!(buckets(name)), rows, "{name}: {found}");
    }
}

/// Every shard clusters its own numbers, and the coordinating node brings the clusters together.
#[tokio::test(flavor = "multi_thread")]
async fn numbers_far_apart_are_in_buckets_of_their_own() {
    let cluster = Cluster::start().await;
    visits(&cluster).await;
    let body = json!({
        "size": 0,
        "query": {"bool": {"must_not": {"range": {"n": {"gte": 8, "lt": 25}}}}},
        "aggs": {"widths": {
            "variable_width_histogram": {"field": "n", "buckets": 2},
            "aggs": {"sum": {"sum": {"field": "n"}}},
        }},
    });

    let (status, found) = cluster
        .call(0, Method::POST, "/visits/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    let expected = json!([
        {"min": 0.0, "key": 3.5, "max": 7.0, "doc_count": 8, "sum": {"value": 28.0}},
        {"min": 25.0, "key": 27.0, "max": 29.0, "doc_count": 5, "sum": {"value": 135.0}},
    ]);
    assert_eq!(found["aggregations"]["widths"]["buckets"], expected);
}

/// Every shard has a sample of its own and sends what is significant in it, with its part of the background.
#[tokio::test(flavor = "multi_thread")]
async fn samples_and_significant_values_come_from_every_node() {
    let cluster = Cluster::start().await;
    visits(&cluster).await;
    let body = json!({
        "size": 0,
        "query": {"range": {"n": {"gte": 14}}},
        "aggs": {
            "tags": {"significant_terms": {"field": "tag"}},
            "words": {"significant_text": {"field": "tag", "background_filter": {"range": {"n": {"gte": 10}}}}},
            "best": {"sampler": {"shard_size": 1}, "aggs": {"tags": {"significant_terms": {"field": "tag", "min_doc_count": 1}}}},
            "one of each": {"diversified_sampler": {"field": "tag"}, "aggs": {"least": {"min": {"field": "n"}}}},
        },
    });

    let (status, found) = cluster
        .call(0, Method::POST, "/visits/_search", Some(&body.to_string()))
        .await;

    assert_eq!(status, StatusCode::OK, "{found}");
    let found = &found["aggregations"];
    let row = |of: &Value| {
        let first = &of["buckets"][0];
        json!([
            of["doc_count"],
            of["bg_count"],
            first["key"],
            first["doc_count"],
            first["bg_count"]
        ])
    };
    assert_eq!(
        row(&found["tags"]),
        json!([16, 30, "t1", 14, 14]),
        "{found}"
    );
    assert_eq!(
        row(&found["words"]),
        json!([16, 20, "t1", 14, 14]),
        "{found}"
    );
    assert_eq!(found["best"]["doc_count"], 3, "{found}");
    assert_eq!(
        row(&found["best"]["tags"]),
        json!([3, 30, "t1", 3, 14]),
        "{found}"
    );
    assert!(
        found["one of each"]["doc_count"].as_u64() > Some(3),
        "{found}"
    );
    assert_eq!(
        found["one of each"]["least"],
        json!({"value": 14.0}),
        "{found}"
    );
}
