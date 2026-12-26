//! `geohex_grid` (ADR 0299), as OpenSearch 3.10.1 counts places in hexagons.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geohex-grid/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    listed::{cases, none, told},
};

/// Edgewit's own tests hold its hexagons against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/aggs/grid/hexagons.json");

/// An index of `documents`, whose ids are their places in the list.
async fn index(documents: impl Iterator<Item = Value>) -> String {
    let name = unique_name("hexagons");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {
            "p": {"type": "geo_point"}, "s": {"type": "geo_shape"},
            "k": {"type": "keyword"}, "n": {"type": "long"},
        }},
    });
    put_index(&name, Some(&body)).await;
    let line = |(id, document)| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n");
    let lines: String = documents.enumerate().map(line).collect();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

#[tokio::test]
async fn aggregations_answer_as_listed() {
    let name = index(cases(LIST, "docs").into_iter()).await;
    let mut others = Vec::new();
    for case in cases(LIST, "cases") {
        let body = json!({"size": 0, "aggs": {"a": case["agg"]}}).to_string();
        let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found = if status == StatusCode::OK {
            answer["aggregations"]["a"].clone()
        } else {
            let error = &answer["error"];
            let root = told(&error["root_cause"][0]);
            json!({"status": status.as_u16(), "error": told(error), "root": root})
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    none(&others);
}

/// Each place in the hexagon of every size around it.
#[tokio::test]
async fn places_are_in_the_hexagons_listed() {
    let places = cases(LIST, "places");
    let documents = places
        .iter()
        .map(|place| json!({"p": {"lat": place[0], "lon": place[1]}}));
    let name = index(documents).await;
    let grid = |precision: usize| {
        let grid = json!({"geohex_grid": {"field": "p", "precision": precision}});
        (precision.to_string(), grid)
    };
    let grids: Value = (0..16).map(grid).collect();
    let ids = json!({"terms": {"field": "_id", "size": 1000}, "aggs": grids});
    let body = json!({"size": 0, "aggs": {"ids": ids}}).to_string();
    let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
    delete_index_quietly(&name).await;
    let buckets = answer["aggregations"]["ids"]["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), places.len());
    for bucket in buckets {
        let id: usize = bucket["key"].as_str().unwrap().parse().unwrap();
        for precision in 0..16 {
            let found = &bucket[precision.to_string()]["buckets"][0]["key"];
            assert_eq!(found, &places[id][2][precision], "{}", places[id]);
        }
    }
}
