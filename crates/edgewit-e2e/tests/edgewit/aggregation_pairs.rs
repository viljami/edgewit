//! Every aggregation inside every bucket aggregation, over fields where each document has a value of its own, on a node
//! with little memory (ADR 0103): each search gets its result or OpenSearch's refusal, and the node stays up.

use std::{fmt::Write as _, sync::Arc};

use edgewit_e2e::edgewit_image;
use reqwest::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::single::Server;

const DOCUMENTS: usize = 100_000;
/// How many searches run at once, each allowed its own share of the memory.
const CLIENTS: usize = 4;

/// The aggregations that make buckets, each as many as it can.
fn buckets() -> Vec<(&'static str, Value)> {
    let parts: serde_json::Map<String, Value> = (0..100)
        .map(|n| (format!("f{n}"), json!({"range": {"n": {"gte": n * 1000}}})))
        .collect();
    let ranges: Vec<Value> = (0..100).map(|n| json!({"from": n * 1000})).collect();
    let networks: Vec<Value> = (0..100)
        .map(|n| json!({"from": format!("10.0.{n}.0")}))
        .collect();
    let rings: Vec<Value> = (0..100).map(|n| json!({"from": n * 100})).collect();
    // The matrix has at most 100 filters, and a bucket for each pair of them.
    let overlapping = parts.clone();
    vec![
        ("terms", json!({"terms": {"field": "k", "size": DOCUMENTS}})),
        (
            "terms_number",
            json!({"terms": {"field": "n", "size": DOCUMENTS}}),
        ),
        (
            "terms_ip",
            json!({"terms": {"field": "ip", "size": DOCUMENTS}}),
        ),
        (
            "multi_terms",
            json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}], "size": DOCUMENTS}}),
        ),
        (
            "composite",
            json!({"composite": {"size": DOCUMENTS, "sources": [{"k": {"terms": {"field": "k"}}}, {"n": {"terms": {"field": "n"}}}]}}),
        ),
        (
            "histogram",
            json!({"histogram": {"field": "n", "interval": 1}}),
        ),
        (
            "date_histogram",
            json!({"date_histogram": {"field": "at", "fixed_interval": "1s"}}),
        ),
        ("range", json!({"range": {"field": "n", "ranges": ranges}})),
        (
            "date_range",
            json!({"date_range": {"field": "at", "ranges": [{"from": "2020-01-01"}, {"to": "2100-01-01"}]}}),
        ),
        ("filters", json!({"filters": {"filters": parts}})),
        ("filter", json!({"filter": {"match_all": {}}})),
        ("missing", json!({"missing": {"field": "none"}})),
        ("global", json!({"global": {}})),
        ("nested", json!({"nested": {"path": "o"}})),
        (
            "ip_range",
            json!({"ip_range": {"field": "ip", "ranges": networks}}),
        ),
        (
            "geo_distance",
            json!({"geo_distance": {"field": "point", "origin": "0,0", "unit": "km", "ranges": rings}}),
        ),
        (
            "geohash_grid",
            json!({"geohash_grid": {"field": "point", "precision": 12, "size": DOCUMENTS}}),
        ),
        (
            "geotile_grid",
            json!({"geotile_grid": {"field": "point", "precision": 29, "size": DOCUMENTS}}),
        ),
        (
            "rare_terms",
            json!({"rare_terms": {"field": "k", "max_doc_count": 100}}),
        ),
        (
            "adjacency_matrix",
            json!({"adjacency_matrix": {"filters": overlapping}}),
        ),
        (
            "auto_date_histogram",
            json!({"auto_date_histogram": {"field": "at", "buckets": 2000}}),
        ),
        (
            "variable_width_histogram",
            json!({"variable_width_histogram": {"field": "n", "buckets": 2000}}),
        ),
        (
            "significant_terms",
            json!({"significant_terms": {"field": "k", "size": DOCUMENTS, "min_doc_count": 1, "percentage": {}}}),
        ),
        ("sampler", json!({"sampler": {"shard_size": DOCUMENTS}})),
        (
            "diversified_sampler",
            json!({"diversified_sampler": {"field": "k", "shard_size": DOCUMENTS}}),
        ),
    ]
}

/// What only stands inside another aggregation, or makes no buckets.
fn leaves() -> Vec<(&'static str, Value)> {
    let quantiles: Vec<usize> = (1..100).collect();
    let mut leaves: Vec<_> = [
        "avg",
        "sum",
        "min",
        "max",
        "stats",
        "extended_stats",
        "value_count",
        "median_absolute_deviation",
    ]
    .into_iter()
    .map(|kind| (kind, json!({kind: {"field": "n"}})))
    .collect();
    leaves.extend([
        ("cardinality", json!({"cardinality": {"field": "k", "precision_threshold": 40_000}})),
        ("percentiles", json!({"percentiles": {"field": "n", "percents": quantiles}})),
        (
            "percentiles_hdr",
            json!({"percentiles": {"field": "n", "hdr": {"number_of_significant_value_digits": 3}}}),
        ),
        ("percentile_ranks", json!({"percentile_ranks": {"field": "n", "values": quantiles}})),
        ("weighted_avg", json!({"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "n"}}})),
        ("top_hits", json!({"top_hits": {"size": 100}})),
        ("geo_bounds", json!({"geo_bounds": {"field": "point"}})),
        ("geo_centroid", json!({"geo_centroid": {"field": "point"}})),
        ("nested_terms", json!({"nested": {"path": "o"}, "aggs": {"c": {"terms": {"field": "o.v", "size": DOCUMENTS}}}})),
        (
            "sampled_terms",
            json!({"sampler": {}, "aggs": {"c": {"terms": {"field": "k", "size": DOCUMENTS}}}}),
        ),
        (
            "significant_text",
            json!({"significant_text": {"field": "k", "size": DOCUMENTS, "min_doc_count": 1, "percentage": {}, "filter_duplicate_text": true}}),
        ),
        (
            "reverse_nested",
            json!({"nested": {"path": "o"}, "aggs": {"c": {"reverse_nested": {}, "aggs": {"d": {"terms": {"field": "k", "size": DOCUMENTS}}}}}}),
        ),
    ]);
    leaves
}

/// A node with `memory` and [`DOCUMENTS`] documents whose fields have as many values.
async fn loaded(memory: &str) -> Server {
    let server = Server::start(&edgewit_image(), &["--memory", memory]).await;
    let mapping = json!({"mappings": {"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "ip": {"type": "ip"},
        "at": {"type": "date"},
        "point": {"type": "geo_point"},
        "o": {"type": "nested", "properties": {"v": {"type": "keyword"}}},
    }}});
    server.ok(Method::PUT, "/load", mapping).await;
    for part in 0..10 {
        let mut lines = String::new();
        for n in part * DOCUMENTS / 10..(part + 1) * DOCUMENTS / 10 {
            let _ = write!(
                lines,
                "{{\"index\":{{}}}}\n{{\"k\":\"k{n}\",\"n\":{n},\"ip\":\"10.{}.{}.{}\",\"at\":{},\
                 \"point\":[{},{}],\"o\":[{{\"v\":\"a{n}\"}},{{\"v\":\"b{n}\"}}]}}\n",
                n >> 16,
                n >> 8 & 255,
                n & 255,
                1_700_000_000_000_u64 + n as u64 * 1000,
                n % 180,
                n % 90,
            );
        }
        let (status, answer) = server.send(Method::POST, "/load/_bulk", lines).await;
        assert_eq!((status, &answer["errors"]), (StatusCode::OK, &json!(false)));
    }
    server.ok(Method::POST, "/load/_refresh", Value::Null).await;
    server
}

/// Why `answer` is neither a result nor a refusal that OpenSearch gives for a search that asks for too much.
fn wrong(status: StatusCode, answer: &Value) -> Option<String> {
    let known = [
        "circuit_breaking_exception",
        "too_many_buckets_exception",
        "search_phase_execution_exception",
        "aggregation_execution_exception",
        "illegal_argument_exception",
        "x_content_parse_exception",
    ];
    let kind = &answer["error"]["type"];
    let fine = if status == StatusCode::OK {
        answer["aggregations"]["a"].is_object()
    } else {
        kind.as_str().is_some_and(|kind| known.contains(&kind))
    };
    (!fine).then(|| format!("{status} {:.300}", answer.to_string()))
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn every_aggregation_in_every_other_leaves_the_node_up(#[values("512m", "1g")] memory: &str) {
    let server = Arc::new(loaded(memory).await);
    let mut pairs = Vec::new();
    for (outer, buckets_of) in buckets() {
        let inner = buckets().into_iter().chain(leaves());
        // OpenSearch has `global` only at the top.
        for (name, inner) in inner.filter(|(name, _)| *name != "global") {
            let mut agg = buckets_of.clone();
            agg["aggs"] = json!({"b": inner});
            pairs.push((format!("{outer} > {name}"), agg));
        }
    }
    let total = pairs.len();
    let pairs = Arc::new(std::sync::Mutex::new(pairs));

    let mut clients = JoinSet::new();
    for _ in 0..CLIENTS {
        let (server, pairs) = (Arc::clone(&server), Arc::clone(&pairs));
        clients.spawn(async move {
            let mut seen = Vec::new();
            loop {
                let next = pairs.lock().expect("the pairs").pop();
                let Some((name, agg)) = next else { return seen };
                let body = json!({"size": 0, "aggs": {"a": agg}}).to_string();
                let (status, answer) = server.send(Method::POST, "/load/_search", body).await;
                seen.push((
                    status,
                    wrong(status, &answer).map(|why| format!("{name}: {why}")),
                ));
            }
        });
    }
    let seen = clients.join_all().await.concat();

    let wrong: Vec<_> = seen.iter().filter_map(|(_, why)| why.as_ref()).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let answered = seen.iter().filter(|(status, _)| *status == StatusCode::OK);
    let answered = answered.count();
    assert!(
        answered > 0 && answered < total,
        "{answered} of {total} got a result"
    );
    let count = server.ok(Method::GET, "/load/_count", Value::Null).await;
    assert_eq!(count["count"], DOCUMENTS);
}
