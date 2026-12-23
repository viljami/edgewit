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
        }},
    });
    let (status, created) = cluster
        .call(0, Method::PUT, "/visits", Some(&mapping.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = String::new();
    for n in 0..30 {
        let mut visit = json!({"ip": format!("10.0.0.{n}"), "n": n, "tag": format!("t{}", n / 14)});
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
