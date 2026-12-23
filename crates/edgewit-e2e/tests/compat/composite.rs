//! The `composite` and `date_range` aggregations.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/date-range/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of three documents in January, February and March 2026.
async fn months() -> String {
    let name = unique_name("composite");
    let body = json!({"mappings": {"properties": {
        "t": {"type": "date"}, "k": {"type": "keyword"}, "n": {"type": "long"},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = [
        r#"{"index":{"_id":"1"}}"#,
        r#"{"t":"2026-01-01T10:00:00Z","k":"a","n":1}"#,
        r#"{"index":{"_id":"2"}}"#,
        r#"{"t":"2026-02-15","k":"b","n":2}"#,
        r#"{"index":{"_id":"3"}}"#,
        r#"{"t":"2026-03-20","k":"a","n":3}"#,
        "",
    ]
    .join("\n");
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

async fn aggregate(name: &str, aggs: &Value) -> Value {
    let body = json!({"size": 0, "aggs": aggs}).to_string();
    let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
    answer["aggregations"].clone()
}

#[rstest]
#[case::terms_and_month(
    json!({"c": {"composite": {"size": 2, "sources": [
        {"k": {"terms": {"field": "k"}}},
        {"m": {"date_histogram": {"field": "t", "calendar_interval": "month"}}},
    ]}, "aggs": {"s": {"sum": {"field": "n"}}}}}),
    json!({"c": {"after_key": {"k": "a", "m": 1_772_323_200_000_u64}, "buckets": [
        {"key": {"k": "a", "m": 1_767_225_600_000_u64}, "doc_count": 1, "s": {"value": 1.0}},
        {"key": {"k": "a", "m": 1_772_323_200_000_u64}, "doc_count": 1, "s": {"value": 3.0}},
    ]}}),
)]
#[case::after(
    json!({"c": {"composite": {"size": 2, "after": {"k": "a", "m": 1_772_323_200_000_u64}, "sources": [
        {"k": {"terms": {"field": "k"}}},
        {"m": {"date_histogram": {"field": "t", "calendar_interval": "month"}}},
    ]}}}),
    json!({"c": {"after_key": {"k": "b", "m": 1_769_904_000_000_u64}, "buckets": [
        {"key": {"k": "b", "m": 1_769_904_000_000_u64}, "doc_count": 1},
    ]}}),
)]
#[case::descending_and_histogram(
    json!({"c": {"composite": {"sources": [
        {"k": {"terms": {"field": "k", "order": "desc"}}},
        {"h": {"histogram": {"field": "n", "interval": 2}}},
    ]}}}),
    json!({"c": {"after_key": {"k": "a", "h": 2.0}, "buckets": [
        {"key": {"k": "b", "h": 2.0}, "doc_count": 1},
        {"key": {"k": "a", "h": 0.0}, "doc_count": 1},
        {"key": {"k": "a", "h": 2.0}, "doc_count": 1},
    ]}}),
)]
#[case::formatted_dates(
    json!({"c": {"composite": {"sources": [
        {"m": {"date_histogram": {"field": "t", "fixed_interval": "30d", "format": "yyyy-MM-dd"}}},
    ]}}}),
    json!({"c": {"after_key": {"m": "2026-03-08"}, "buckets": [
        {"key": {"m": "2025-12-08"}, "doc_count": 1},
        {"key": {"m": "2026-02-06"}, "doc_count": 1},
        {"key": {"m": "2026-03-08"}, "doc_count": 1},
    ]}}),
)]
#[case::date_range_formatted(
    json!({"r": {"date_range": {"field": "t", "format": "yyyy-MM", "ranges": [
        {"to": "2026-02"}, {"from": "2026-02", "to": "2026-03"}, {"from": "2026-03"},
    ]}}}),
    json!({"r": {"buckets": [
        {"key": "*-2026-02", "to": 1.769_904e12, "to_as_string": "2026-02", "doc_count": 1},
        {"key": "2026-02-2026-03", "from": 1.769_904e12, "from_as_string": "2026-02",
         "to": 1.772_323_2e12, "to_as_string": "2026-03", "doc_count": 1},
        {"key": "2026-03-*", "from": 1.772_323_2e12, "from_as_string": "2026-03", "doc_count": 1},
    ]}}),
)]
#[case::date_range_math_and_keyed(
    json!({"r": {"date_range": {"field": "t", "keyed": true, "ranges": [
        {"key": "january", "to": "2026-01-01||+1M"},
    ]}}}),
    json!({"r": {"buckets": {"january": {
        "to": 1.769_904e12, "to_as_string": "2026-02-01T00:00:00.000Z", "doc_count": 1,
    }}}}),
)]
#[case::date_range_time_zone(
    json!({"r": {"date_range": {"field": "t", "time_zone": "+02:00", "ranges": [{"from": "2026-02-15"}]}}}),
    json!({"r": {"buckets": [{
        "key": "2026-02-15T00:00:00.000+02:00-*", "from": 1.771_106_4e12,
        "from_as_string": "2026-02-15T00:00:00.000+02:00", "doc_count": 2,
    }]}}),
)]
#[tokio::test]
async fn buckets_come_out_as_opensearch_shows_them(#[case] aggs: Value, #[case] expected: Value) {
    let name = months().await;

    let aggregations = aggregate(&name, &aggs).await;

    delete_index_quietly(&name).await;
    assert_eq!(aggregations, expected);
}

#[tokio::test]
async fn no_matches_give_no_buckets_and_no_after_key() {
    let name = months().await;
    let body = json!({"size": 0, "query": {"term": {"k": "zz"}}, "aggs": {"c": {"composite": {"sources": [
        {"m": {"terms": {"field": "k"}}},
    ]}}}});

    let answer = ok("POST", &format!("/{name}/_search"), Some(&body.to_string())).await;

    delete_index_quietly(&name).await;
    assert_eq!(answer["aggregations"], json!({"c": {"buckets": []}}));
}

#[rstest]
#[case::no_sources(
    r#"{"c":{"composite":{"sources":[]}}}"#,
    "x_content_parse_exception",
    "[composite] failed to parse field [sources]"
)]
#[case::bad_source(
    r#"{"c":{"composite":{"sources":[{"m":{"range":{"field":"n"}}}]}}}"#,
    "x_content_parse_exception",
    "[composite] failed to parse field [sources]"
)]
#[case::after_missing_a_source(
    r#"{"c":{"composite":{"sources":[{"m":{"terms":{"field":"k"}}}],"after":{"x":1}}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::nested(
    r#"{"o":{"terms":{"field":"k"},"aggs":{"c":{"composite":{"sources":[{"m":{"terms":{"field":"k"}}}]}}}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::date_range_on_keyword(
    r#"{"r":{"date_range":{"field":"k","ranges":[{"from":2}]}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[tokio::test]
async fn a_bad_request_is_refused(#[case] aggs: &str, #[case] kind: &str, #[case] reason: &str) {
    let name = months().await;

    let (status, answer) = call(
        "POST",
        &format!("/{name}/_search"),
        Some(&format!(r#"{{"size":0,"aggs":{aggs}}}"#)),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], kind, "{answer}");
    assert!(
        answer["error"]["reason"]
            .as_str()
            .unwrap()
            .ends_with(reason),
        "{answer}"
    );
}

/// The values of a `boolean` source are booleans, in `after_key` too, which finds the next page.
#[tokio::test]
async fn a_boolean_source_pages_by_booleans() {
    let index = crate::filter_aggs::index().await;
    let mut pages = Vec::new();
    let mut composite = json!({"size": 1, "sources": [{"b": {"terms": {"field": "b"}}}]});
    for _ in 0..3 {
        let shown = aggregate(&index, &json!({"c": {"composite": composite}})).await;
        composite["after"] = shown["c"]["after_key"].clone();
        pages.push(shown["c"]["buckets"].clone());
    }
    delete_index_quietly(&index).await;
    let page = |value: bool, count: u32| json!([{"key": {"b": value}, "doc_count": count}]);
    assert_eq!(pages, [page(false, 1), page(true, 2), json!([])]);
}
