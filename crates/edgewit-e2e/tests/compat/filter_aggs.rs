//! The aggregations a query or a missing value makes: `filter`, `filters`, `global` and `missing`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/filter/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/global/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/missing/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of two shards with fruit: a keyword `k`, numbers `n` and `d`, a date `at`, a boolean `b`, an address `ip`,
/// a text `t` and nested objects `c`. No field is in every document, and the last has none.
pub async fn index() -> String {
    let index = unique_name("fruit");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"}, "n": {"type": "long"}, "d": {"type": "double"}, "at": {"type": "date"},
            "b": {"type": "boolean"}, "ip": {"type": "ip"}, "t": {"type": "text"},
            "c": {"type": "nested", "properties": {"u": {"type": "keyword"}, "s": {"type": "integer"}}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let documents = [
        json!({"k": "apple", "n": 1, "d": 1.5, "at": "2026-01-01", "b": true, "ip": "10.0.0.1", "t": "red fruit",
               "c": [{"u": "x", "s": 1}, {"u": "y", "s": 2}]}),
        json!({"k": "avocado", "n": 2, "d": 2.5, "at": "2026-01-02", "b": false, "ip": "10.0.0.2", "t": "green fruit",
               "c": [{"u": "x", "s": 3}]}),
        json!({"k": ["banana", "apple"], "n": [2, 3], "at": "2026-01-03", "t": "yellow fruit"}),
        json!({"k": "cherry", "n": -4, "d": 0, "b": true, "t": "red berry", "c": [{"u": "z", "s": 5}]}),
        json!({"n": 5}),
        json!({"k": "Beet", "t": "red root", "ip": "::1"}),
        json!({}),
    ];
    let lines: Vec<String> = documents
        .iter()
        .zip(1..)
        .map(|(document, id)| {
            format!(
                "{}\n{document}\n",
                json!({"index": {"_id": id.to_string()}})
            )
        })
        .collect();
    let lines = lines.concat();
    let path = format!("/{index}/_bulk?refresh=true");
    let (_, answer) = call("POST", &path, Some(&lines)).await;
    assert_eq!(answer["errors"], json!(false), "{answer}");
    index
}

/// The aggregations of a search with `query`, or its status and the type and reason of what caused its error.
pub async fn aggregated(index: &str, query: &Value, aggs: &Value) -> Value {
    aggregated_by(&format!("/{index}/_search"), query, aggs).await
}

/// The same for the search at `path`, which can have parameters.
pub async fn aggregated_by(path: &str, query: &Value, aggs: &Value) -> Value {
    let body = json!({"size": 0, "query": query, "aggs": aggs}).to_string();
    let (status, answer) = call("POST", path, Some(&body)).await;
    let root = &answer["error"]["root_cause"][0];
    if root.is_null() {
        return answer["aggregations"].clone();
    }
    let text = |name: &str| root[name].as_str().unwrap_or_default().to_owned();
    json!(format!(
        "{} {}: {}",
        status.as_u16(),
        text("type"),
        text("reason")
    ))
}

fn all() -> Value {
    json!({"match_all": {}})
}

fn red() -> Value {
    json!({"match": {"t": "red"}})
}

fn terms(field: &str) -> Value {
    json!({"terms": {"field": field}})
}

fn sum() -> Value {
    json!({"s": {"sum": {"field": "n"}}})
}

/// The one document that has them holds both values that `fruit.k` of a hit shows.
fn first_hit(field: &str) -> Value {
    json!({"h": {"top_hits": {"size": 2, "_source": false, "sort": [{field: "asc"}]}}})
}

/// The `_id`s of the hits in `result`, with every other part of it but the counts left out.
fn ids(result: &Value) -> Value {
    match result {
        Value::Object(fields) if fields.contains_key("hits") => {
            let hits = fields["hits"]["hits"].as_array().unwrap();
            hits.iter().map(|hit| hit["_id"].clone()).collect()
        }
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(name, field)| (name.clone(), ids(field)));
            Value::Object(fields.collect())
        }
        Value::Array(items) => items.iter().map(ids).collect(),
        other => other.clone(),
    }
}

/// A `filter` counts the documents its query matches, and shows the aggregations inside for them.
#[rstest]
#[case::with_a_sum("with_a_sum", json!({"a": {"filter": {"term": {"k": "apple"}}, "aggs": sum()}}))]
#[case::with_terms("with_terms", json!({"a": {"filter": red(), "aggs": {"k": terms("k")}}}))]
#[case::nested_query(
    "nested_query",
    json!({"f": {"filter": {"nested": {"path": "c", "query": {"term": {"c.u": "x"}}}},
                 "aggs": {"c": {"nested": {"path": "c"}, "aggs": {"u": terms("c.u")}}}}})
)]
#[case::on_objects(
    "on_objects",
    json!({"c": {"nested": {"path": "c"}, "aggs": {
        "f": {"filter": {"range": {"c.s": {"gte": 2}}},
              "aggs": {"u": terms("c.u"), "r": {"reverse_nested": {}, "aggs": {"k": terms("k")}}}},
        "g": {"filters": {"other_bucket": true, "filters": {"x": {"term": {"c.u": "x"}}}}},
        "root": {"filter": {"term": {"k": "apple"}}},
        "m": {"missing": {"field": "c.s"}},
    }}})
)]
#[case::as_a_path(
    "as_a_path",
    json!({"h": {"histogram": {"field": "n", "interval": 5}, "aggs": {
        "f": {"filter": red(), "aggs": sum()},
        "fs": {"filters": {"filters": {"r": red()}}, "aggs": sum()},
        "b": {"bucket_script": {"buckets_path": {"r": "f>_count", "s": "f>s"}, "script": "params.r + params.s"}},
        "c": {"bucket_script": {"buckets_path": {"r": "fs['r']>_count", "s": "fs['r']>s"}, "script": "params.r + params.s"}},
    }}})
)]
#[case::composite_inside(
    "composite_inside",
    json!({"f": {"filter": red(), "aggs": {
        "c": {"composite": {"size": 2, "sources": [{"k": {"terms": {"field": "k"}}}]}, "aggs": sum()},
        "m": {"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}]}},
    }}})
)]
#[tokio::test]
async fn a_filter_makes_a_bucket(#[case] name: &str, #[case] aggs: Value) {
    let index = index().await;
    let result = aggregated(&index, &all(), &aggs).await;
    delete_index_quietly(&index).await;
    insta::with_settings!({snapshot_suffix => name}, { insta::assert_json_snapshot!(result) });
}

/// A `global` sees every document, whatever the search's query, and `missing` those without a value.
#[tokio::test]
async fn global_and_missing_make_a_bucket() {
    let index = index().await;
    let apples = json!({"term": {"k": "apple"}});
    let global = json!({
        "g": {"global": {}, "meta": {"x": 1}, "aggs": {
            "k": terms("k"), "f": {"filter": red()}, "c": {"nested": {"path": "c"}, "aggs": {"u": terms("c.u")}},
        }},
        "n": {"sum": {"field": "n"}},
    });
    let missing = json!({
        "k": {"missing": {"field": "k"}, "aggs": sum()}, "at": {"missing": {"field": "at"}},
        "b": {"missing": {"field": "b"}}, "ip": {"missing": {"field": "ip"}}, "d": {"missing": {"field": "d"}},
        "id": {"missing": {"field": "_id"}}, "unmapped": {"missing": {"field": "zz"}},
        "filled": {"missing": {"field": "k", "missing": "none"}},
    });
    let shown = json!({
        "global": aggregated(&index, &apples, &global).await,
        "missing": aggregated(&index, &all(), &missing).await,
    });
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

/// `top_hits` inside shows the documents of the bucket.
#[tokio::test]
async fn top_hits_show_the_documents_of_the_bucket() {
    let index = index().await;
    let apples = json!({"term": {"k": "apple"}});
    let filters =
        json!({"filters": {"filters": [red()], "other_bucket": true}, "aggs": first_hit("k")});
    let of_red = json!({
        "f": {"filter": red(), "aggs": first_hit("k")}, "fs": filters,
        "m": {"missing": {"field": "k"}, "aggs": first_hit("n")},
        "t": {"terms": {"field": "b"}, "aggs": {"f": {"filter": red(), "aggs": first_hit("k")}}},
    });
    let global = json!({"g": {"global": {}, "aggs": first_hit("n")}});
    let shown = json!({
        "all": ids(&aggregated(&index, &all(), &of_red).await),
        "apples": ids(&aggregated(&index, &apples, &global).await),
    });
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

/// `terms` orders its buckets by a bucket inside or a metric in it.
#[rstest]
#[case::count("f", &["Beet", "apple", "cherry", "avocado", "banana"])]
#[case::doc_count("f.doc_count", &["Beet", "apple", "cherry", "avocado", "banana"])]
#[case::metric("f>s", &["apple", "Beet", "avocado", "banana", "cherry"])]
#[case::missing("m", &["Beet", "apple", "banana", "avocado", "cherry"])]
#[tokio::test]
async fn terms_order_by_a_bucket_inside(#[case] path: &str, #[case] expected: &[&str]) {
    let index = index().await;
    let aggs = json!({"a": {"terms": {"field": "k", "order": {path: "desc"}}, "aggs": {
        "f": {"filter": red(), "aggs": sum()}, "m": {"missing": {"field": "d"}},
    }}});
    let result = aggregated(&index, &all(), &aggs).await;
    delete_index_quietly(&index).await;
    let buckets = result["a"]["buckets"].as_array().unwrap();
    let keys: Vec<&str> = buckets.iter().filter_map(|b| b["key"].as_str()).collect();
    assert_eq!(keys, expected);
}

/// What the aggregations refuse, by the first cause of the error.
#[tokio::test]
async fn bodies_that_do_not_fit_are_refused() {
    let index = index().await;
    let composite = json!({"c": {"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}}});
    let order = |path: &str| json!({"terms": {"field": "k", "order": {path: "desc"}}, "aggs": {"f": {"filters": {"filters": {"r": red()}}}}});
    let mut shown = Vec::new();
    for agg in [
        json!({"filter": []}),
        json!({"filter": "x"}),
        json!({"filter": {"nope": {}}}),
        json!({"filter": {"term": {"k": "a"}, "range": {"n": {}}}}),
        json!({"global": null}),
        json!({"global": []}),
        json!({"global": {"x": 1}}),
        json!({"global": {"x": {}}}),
        json!({"terms": {"field": "k"}, "aggs": {"g": {"global": {}}}}),
        json!({"filter": all(), "aggs": {"g": {"global": {}}}}),
        json!({"missing": {}}),
        json!({"missing": {"field": "n", "x": 1}}),
        json!({"missing": {"field": "t"}}),
        order("f"),
        order("f>r"),
        order("x"),
        json!({"global": {}, "aggs": composite}),
        json!({"missing": {"field": "d"}, "aggs": composite}),
        json!({"filters": {"filters": [red()]}, "aggs": composite}),
        json!({"terms": {"field": "k"}, "aggs": {"f": {"filter": all(), "aggs": composite}}}),
        json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}]}, "aggs": composite}),
    ] {
        let error = aggregated(&index, &all(), &json!({"a": agg})).await;
        shown.push(json!({"agg": agg.to_string(), "error": error}));
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
