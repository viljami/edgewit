//! `children` and `parent` as OpenSearch 3.10.1 answers them (ADR 0232), on the index of `join.rs`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/children/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/parent/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::delete_index_quietly,
    join::{answers, posts},
};

/// The aggregation `kind` of the children `name` with `aggs` inside.
fn to(kind: &str, name: &str, aggs: &Value) -> Value {
    json!({kind: {"type": name}, "aggs": aggs})
}

async fn aggregated(name: &str, aggs: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let bodies = aggs
        .into_iter()
        .map(|aggs| json!({"size": 0, "aggs": aggs}));
    answers(name, bodies).await
}

#[tokio::test]
async fn over_every_document() {
    let name = posts().await;
    let inside = json!({"n": {"sum": {"field": "n"}}, "k": {"terms": {"field": "k"}}});
    let mut asked = Vec::new();
    for kind in ["children", "parent"] {
        for relation in ["answer", "note.short", "vote", "question", "other"] {
            asked.push(json!({"x": to(kind, relation, &inside)}));
        }
        for body in [
            json!({}),
            json!({"type": null}),
            json!({"type": 1}),
            json!({"type": "answer", "x": "y"}),
            json!({"type": ["answer"]}),
        ] {
            asked.push(json!({"x": {kind: body}}));
        }
    }
    assert_json_snapshot!(aggregated(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn inside_other_buckets_and_each_other() {
    let name = posts().await;
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let votes = json!({"y": to("children", "vote", &sum)});
    let back = json!({"y": to("parent", "answer", &sum), "z": to("children", "vote", &sum)});
    let down = to("children", "answer", &sum);
    let asked = [
        json!({"k": {"terms": {"field": "k"}, "aggs": {"x": down, "y": to("parent", "answer", &sum)}}}),
        json!({"k": {"terms": {"field": "k", "order": {"x>n": "desc"}}, "aggs": {"x": down}}}),
        json!({"k": {"terms": {"field": "k", "order": {"x": "desc"}}, "aggs": {"x": down}}}),
        json!({"x": to("children", "answer", &votes)}),
        json!({"x": to("children", "answer", &back)}),
        json!({"g": {"global": {}, "aggs": {"x": down}}}),
        json!({"f": {"filter": {"match": {"t": "bread"}}, "aggs": {"x": down}}}),
        json!({"h": {"histogram": {"field": "n", "interval": 10}, "aggs": {"x": down}}}),
        json!({"s": {"sampler": {"shard_size": 20}, "aggs": {"x": down}}}),
        json!({"c": {"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}, "aggs": {"x": down}}}),
    ];
    assert_json_snapshot!(aggregated(&name, asked).await);
    delete_index_quietly(&name).await;
}

/// What the relatives of a bucket are given to.
fn others() -> [Value; 14] {
    [
        json!({"stats": {"field": "n"}}),
        json!({"percentiles": {"field": "n"}}),
        json!({"cardinality": {"field": "k"}}),
        json!({"filter": {"match": {"t": "yeast"}}}),
        json!({"filters": {"filters": {"a": {"term": {"k": "a"}}, "b": {"term": {"k": "b"}}}}}),
        json!({"missing": {"field": "k"}}),
        json!({"range": {"field": "n", "ranges": [{"to": 20}, {"from": 20}]}}),
        json!({"histogram": {"field": "n", "interval": 25}}),
        json!({"terms": {"field": "k", "min_doc_count": 0}}),
        json!({"sampler": {"shard_size": 100}, "aggs": {"n": {"max": {"field": "n"}}}}),
        json!({"top_hits": {"sort": ["n"], "_source": ["n"]}}),
        json!({"terms": {"field": "k"}, "aggs": {"h": {"top_hits": {"size": 1, "sort": ["n"], "_source": false}}}}),
        json!({"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}}),
        json!({"global": {}}),
    ]
}

#[tokio::test]
async fn with_others_inside() {
    let name = posts().await;
    let mut asked = Vec::new();
    for inside in others() {
        for kind in ["children", "parent"] {
            asked.push(json!({"x": to(kind, "answer", &json!({"y": inside}))}));
        }
    }
    assert_json_snapshot!(aggregated(&name, asked).await);
    delete_index_quietly(&name).await;
}

/// The relatives of several buckets lie among each other.
#[tokio::test]
async fn with_others_inside_each_bucket() {
    let name = posts().await;
    let mut asked = Vec::new();
    for inside in others() {
        for kind in ["children", "parent"] {
            let relatives = to(kind, "answer", &json!({"y": inside}));
            asked.push(json!({"k": {"terms": {"field": "k"}, "aggs": {"x": relatives}}}));
        }
    }
    assert_json_snapshot!(aggregated(&name, asked).await);
    delete_index_quietly(&name).await;
}

/// The relatives are those of the matches, whether they match too or not.
#[tokio::test]
async fn of_the_matches() {
    let name = posts().await;
    let hits = json!({"h": {"top_hits": {"sort": ["n"], "_source": false}}});
    let aggs = json!({"x": to("children", "answer", &hits), "y": to("parent", "answer", &hits)});
    let asked = [
        json!({"query": {"match": {"t": "bread"}}}),
        json!({"query": {"term": {"j": "answer"}}}),
        json!({"query": {"match": {"t": "oven"}}, "min_score": 0.6}),
        json!({"query": {"match_none": {}}}),
        json!({"post_filter": {"term": {"k": "a"}}}),
    ];
    let asked = asked.map(|mut body| {
        body["size"] = json!(0);
        body["aggs"] = aggs.clone();
        body
    });
    assert_json_snapshot!(answers(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn named_by_others() {
    let name = posts().await;
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let down = to("children", "answer", &sum);
    let paths = json!({"n": "x>n", "count": "x._count"});
    let asked = [
        json!({"k": {"terms": {"field": "k"}, "aggs": {
            "x": down,
            "kept": {"bucket_selector": {"buckets_path": {"c": "x>_count"}, "script": "params.c > 1"}},
        }}, "most": {"max_bucket": {"buckets_path": "k>x>n"}}}),
        json!({"k": {"terms": {"field": "k"}, "aggs": {
            "x": down,
            "both": {"bucket_script": {"buckets_path": paths, "script": "params.n"}},
        }}}),
        json!({"most": {"max_bucket": {"buckets_path": "x>n"}}, "x": down}),
        json!({"most": {"max_bucket": {"buckets_path": "x>n"}}, "x": to("parent", "answer", &sum)}),
    ];
    assert_json_snapshot!("named_by_others", aggregated(&name, asked).await);
    let aggs = json!({"x": down, "y": to("parent", "answer", &sum)});
    let body = json!({"size": 0, "aggs": aggs}).to_string();
    let path = format!("/{name}/_search?typed_keys=true");
    let typed = ok("POST", &path, Some(&body)).await;
    assert_json_snapshot!("typed", typed["aggregations"]);
    delete_index_quietly(&name).await;
}
