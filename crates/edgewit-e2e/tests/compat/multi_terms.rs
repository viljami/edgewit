//! The `multi_terms` aggregation.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/multi-terms/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Five documents: `k` a, a, b, b, c; `s` 200, 200, 404, 200 and none; one date.
async fn requests() -> String {
    let name = unique_name("multi-terms");
    let body = json!({"mappings": {"properties": {
        "s": {"type": "integer"}, "k": {"type": "keyword"}, "t": {"type": "date"},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = [
        r#"{"index":{"_id":"1"}}"#,
        r#"{"s":200,"k":"a","t":"2024-01-01"}"#,
        r#"{"index":{"_id":"2"}}"#,
        r#"{"s":200,"k":"a"}"#,
        r#"{"index":{"_id":"3"}}"#,
        r#"{"s":404,"k":"b"}"#,
        r#"{"index":{"_id":"4"}}"#,
        r#"{"s":200,"k":"b"}"#,
        r#"{"index":{"_id":"5"}}"#,
        r#"{"k":"c"}"#,
        "",
    ]
    .join("\n");
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

fn bucket(key: Value, shown: &str, count: u64) -> Value {
    json!({"key": key, "key_as_string": shown, "doc_count": count})
}

fn with_max(mut bucket: Value, max: f64) -> Value {
    bucket["x"] = json!({"value": max});
    bucket
}

fn result(other: u64, buckets: Vec<Value>) -> Value {
    json!({"m": {"doc_count_error_upper_bound": 0, "sum_other_doc_count": other, "buckets": buckets}})
}

#[rstest]
#[case::largest_first_cut_to_size(
    json!({"m": {"multi_terms": {"terms": [{"field": "k"}, {"field": "s"}], "size": 2},
                 "aggs": {"x": {"max": {"field": "s"}}}}}),
    result(1, vec![
        with_max(bucket(json!(["a", 200]), "a|200", 2), 200.0),
        with_max(bucket(json!(["b", 200]), "b|200", 1), 200.0),
    ]),
)]
#[case::dates_as_text(
    json!({"m": {"multi_terms": {"terms": [{"field": "k"}, {"field": "t"}]}}}),
    result(0, vec![bucket(json!(["a", "2024-01-01T00:00:00.000Z"]), "a|2024-01-01T00:00:00.000Z", 1)]),
)]
#[case::key_descending_with_missing(
    json!({"m": {"multi_terms": {"terms": [{"field": "k"}, {"field": "s", "missing": 0}],
                                 "order": {"_key": "desc"}}}}),
    result(0, vec![
        bucket(json!(["c", 0]), "c|0", 1),
        bucket(json!(["b", 404]), "b|404", 1),
        bucket(json!(["b", 200]), "b|200", 1),
        bucket(json!(["a", 200]), "a|200", 2),
    ]),
)]
#[case::min_doc_count(
    json!({"m": {"multi_terms": {"terms": [{"field": "k"}, {"field": "s"}], "min_doc_count": 2,
                                 "order": {"x": "desc"}}, "aggs": {"x": {"max": {"field": "s"}}}}}),
    result(0, vec![with_max(bucket(json!(["a", 200]), "a|200", 2), 200.0)]),
)]
#[case::by_a_metric(
    json!({"m": {"multi_terms": {"terms": [{"field": "s"}, {"field": "k"}], "order": {"x": "desc"}},
                 "aggs": {"x": {"max": {"field": "s"}}}}}),
    result(0, vec![
        with_max(bucket(json!([404, "b"]), "404|b", 1), 404.0),
        with_max(bucket(json!([200, "a"]), "200|a", 2), 200.0),
        with_max(bucket(json!([200, "b"]), "200|b", 1), 200.0),
    ]),
)]
#[tokio::test]
async fn buckets_come_out_as_opensearch_shows_them(#[case] aggs: Value, #[case] expected: Value) {
    let name = requests().await;
    let body = json!({"size": 0, "aggs": aggs}).to_string();

    let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(answer["aggregations"], expected);
}

#[tokio::test]
async fn one_term_is_refused() {
    let name = requests().await;
    let body = r#"{"size":0,"aggs":{"m":{"multi_terms":{"terms":[{"field":"k"}]}}}}"#;

    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["type"], "x_content_parse_exception",
        "{answer}"
    );
    assert_eq!(
        answer["error"]["reason"], "[1:61] [multi_terms] failed to parse field [terms]",
        "{answer}"
    );
}
