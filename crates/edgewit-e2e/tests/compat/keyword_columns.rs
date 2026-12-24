//! A `keyword` with `index: false`, which only its doc values hold: every query, sort and aggregation on it, over documents
//! with several values, with a normalizer, in `nested` objects and in several segments.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index-parameter/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// An index of ten documents in three segments. `k` and `n.k` have no index, `low` has a normalizer too.
async fn index() -> Transcript {
    let bare = json!({"type": "keyword", "index": false});
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "analysis": {"normalizer": {
            "small": {"type": "custom", "filter": ["lowercase"]},
        }}},
        "mappings": {"properties": {
            "i": {"type": "long"},
            "k": bare,
            "low": {"type": "keyword", "index": false, "normalizer": "small"},
            "t": {"type": "text", "fields": {"raw": bare}},
            "n": {"type": "nested", "properties": {"k": bare}},
        }},
    });
    let mut t = Transcript::create("keyword-columns", &body).await;
    let values = [
        json!("alpha"),
        json!("alpine"),
        json!(["alpha", "gamma"]),
        json!("beta"),
        json!(null),
        json!("Alpha"),
        json!(["delta", "delta"]),
        json!(""),
        json!("\u{e4}lg"),
        json!("gamma"),
    ];
    for (part, chunk) in values.chunks(4).enumerate() {
        let mut lines = String::new();
        for (place, value) in chunk.iter().enumerate() {
            let id = (part * 4 + place).to_string();
            let doc = json!({"i": id, "k": value, "low": value, "t": value, "n": [{"k": value}, {"k": "own"}]});
            writeln!(lines, "{}\n{doc}", json!({"index": {"_id": id}})).unwrap();
        }
        t.setup("POST", "/{index}/_bulk?refresh=true", &lines).await;
    }
    t
}

async fn search(t: &mut Transcript, body: Value) {
    let path = "/{index}/_search?filter_path=hits.total.value,hits.hits._id,hits.hits._score,hits.hits.sort,aggregations,\
                suggest,error.root_cause,status";
    t.send("POST", path, Some(&body.to_string())).await;
}

#[tokio::test]
async fn every_query_finds_a_keyword_that_only_doc_values_hold() {
    let mut t = index().await;
    for query in [
        json!({"term": {"k": "alpha"}}),
        json!({"term": {"k": {"value": "alpha", "boost": 3}}}),
        json!({"term": {"k": {"value": "ALPHA", "case_insensitive": true}}}),
        json!({"term": {"k": "nowhere"}}),
        json!({"term": {"k": ""}}),
        json!({"term": {"low": "ALPHA"}}),
        json!({"term": {"t.raw": "gamma"}}),
        json!({"terms": {"k": ["alpha", "beta", "nowhere"], "boost": 2}}),
        json!({"match": {"k": "beta"}}),
        json!({"match": {"k": {"query": "alphe", "fuzziness": 1}}}),
        json!({"prefix": {"k": "al"}}),
        json!({"wildcard": {"k": {"value": "*a", "boost": 2}}}),
        json!({"regexp": {"k": "al.*|b.*"}}),
        json!({"fuzzy": {"k": "gamme"}}),
        json!({"fuzzy": {"k": {"value": "alphxxe", "fuzziness": 2, "prefix_length": 2}}}),
        json!({"range": {"k": {"gte": "alpine", "lt": "gamma"}}}),
        json!({"exists": {"field": "k"}}),
        json!({"bool": {"must": {"term": {"k": "alpha"}}, "must_not": {"term": {"k": "gamma"}}}}),
        json!({"query_string": {"query": "k:(al* OR beta) AND NOT k:alpine"}}),
        json!({"nested": {"path": "n", "query": {"term": {"n.k": "alpha"}}}}),
        json!({"nested": {"path": "n", "query": {"prefix": {"n.k": "o"}}}}),
    ] {
        search(
            &mut t,
            json!({"query": query, "sort": ["_score", {"i": "asc"}], "track_scores": true}),
        )
        .await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn sorts_aggregations_and_suggestions_read_a_keyword_that_only_doc_values_hold() {
    let mut t = index().await;
    for body in [
        json!({"sort": [{"k": "asc"}, {"i": "asc"}]}),
        json!({"sort": [{"low": {"order": "desc", "missing": "_first"}}, {"i": "asc"}], "size": 4}),
        json!({"size": 0, "aggs": {"k": {"terms": {"field": "k"}}, "n": {"cardinality": {"field": "k"}},
            "none": {"missing": {"field": "k"}}, "count": {"value_count": {"field": "k"}}}}),
        json!({"size": 0, "aggs": {"n": {"nested": {"path": "n"}, "aggs": {"k": {"terms": {"field": "n.k"}}}}}}),
        json!({"size": 0, "suggest": {"s": {"text": "alphe", "term": {"field": "k"}}}}),
    ] {
        search(&mut t, body).await;
    }
    assert_json_snapshot!(t.finish().await);
}
