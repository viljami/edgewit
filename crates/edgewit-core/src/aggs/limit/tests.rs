use rstest::rstest;
use serde_json::{Value, json};

use super::Counter;
use crate::{json_tree, search::request};

#[rstest]
#[case::metric(json!({"m": {"max": {"field": "n"}}}), json!({"m": {"value": 1}}), 0)]
#[case::flat(
    json!({"t": {"terms": {"field": "k"}}}),
    json!({"t": {"buckets": [{"key": "x"}, {"key": "y"}]}}),
    2
)]
#[case::by_key(
    json!({"r": {"range": {"field": "n", "keyed": true, "ranges": [{"to": 1}]}}}),
    json!({"r": {"buckets": {"*-1.0": {"doc_count": 0}}}}),
    1
)]
#[case::nested(
    json!({"t": {"terms": {"field": "k"}, "aggs": {"u": {"terms": {"field": "l"}}}}}),
    json!({"t": {"buckets": [
        {"key": "x", "u": {"buckets": [{"key": "a"}, {"key": "b"}]}},
        {"key": "y", "u": {"buckets": [{"key": "a"}]}}
    ]}}),
    5
)]
#[case::the_chain_of_a_composite_waits(
    json!({"c": {"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}}}),
    json!({"c\u{1}composite": {"buckets": [{"key": "x"}, {"key": "y"}]}, "c": {"buckets": [{"key": {"k": "x"}}]}}),
    1
)]
#[case::inside_a_composite(
    json!({"c": {
        "composite": {"sources": [{"k": {"terms": {"field": "k"}}}, {"l": {"terms": {"field": "l"}}}]},
        "aggs": {"u": {"terms": {"field": "m"}}}
    }}),
    json!({"c": {"buckets": [
        {"key": {"k": "x", "l": "y"}, "u": {"buckets": [{"key": "a"}, {"key": "b"}]}},
        {"key": {"k": "x", "l": "z"}, "u": {"buckets": []}}
    ]}}),
    4
)]
fn every_level_counts(#[case] aggs: Value, #[case] rendered: Value, #[case] expected: usize) {
    assert_eq!(counted(&aggs, &rendered, usize::MAX), Ok(expected));
}

/// The buckets of `rendered`, or what was counted when they passed `limit`.
fn counted(aggs: &Value, rendered: &Value, limit: usize) -> Result<usize, usize> {
    let body = json!({"aggs": aggs}).to_string();
    let node = json_tree::parse(&body).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let mut counter = Counter { limit, count: 0 };
    match counter.add_all(&request.aggs.unwrap(), rendered.as_object().unwrap()) {
        Ok(()) => Ok(counter.count),
        Err(_) => Err(counter.count),
    }
}

/// `count` buckets of one document each, with `more` in each.
fn buckets(count: usize, more: &Value) -> Vec<Value> {
    let mut bucket = json!({"key": 0, "doc_count": 1});
    bucket
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    vec![bucket; count]
}

/// What OpenSearch 3.10.1 had counted when it refused eight buckets of five each at limits of 10 and 23.
#[rstest]
#[case::ranges_in_ranges("range", "range", [13, 28])]
#[case::terms_in_ranges("range", "terms", [11, 24])]
#[case::ranges_in_terms("terms", "range", [15, 25])]
#[case::terms_in_terms("terms", "terms", [11, 24])]
#[case::ranges_in_a_histogram("histogram", "range", [15, 25])]
#[case::histograms_in_ranges("range", "histogram", [13, 28])]
fn the_count_of_an_error_depends_on_the_order(
    #[case] outer: &str,
    #[case] inner: &str,
    #[case] expected: [usize; 2],
) {
    let agg = |kind: &str| match kind {
        "range" => json!({"range": {"field": "n", "ranges": [{"from": 1}]}}),
        "histogram" => json!({"histogram": {"field": "n", "interval": 1}}),
        _ => json!({"terms": {"field": "k"}}),
    };
    let mut aggs = agg(outer);
    aggs["aggs"] = json!({"i": agg(inner)});
    let inside = json!({"i": {"buckets": buckets(5, &json!({}))}});
    let rendered = json!({"o": {"buckets": buckets(8, &inside)}});
    for (limit, expected) in [10, 23].into_iter().zip(expected) {
        assert_eq!(
            counted(&json!({"o": aggs}), &rendered, limit),
            Err(expected),
            "limit {limit}"
        );
    }
}

/// One bucket with documents and ten without, each showing five ranges: OpenSearch counts the ranges of an empty bucket
/// once.
#[test]
fn the_empty_buckets_of_a_histogram_share_their_sub_aggregations() {
    let ranges = json!({"r": {"buckets": buckets(5, &json!({}))}});
    let mut shown = buckets(1, &ranges);
    let mut empty = buckets(10, &ranges);
    for bucket in &mut empty {
        bucket["doc_count"] = json!(0);
    }
    shown.extend(empty);
    let aggs = json!({"h": {
        "histogram": {"field": "n", "interval": 20},
        "aggs": {"r": {"range": {"field": "n", "ranges": [{"from": 1}]}}}
    }});
    let rendered = json!({"h": {"buckets": shown}});
    assert_eq!(counted(&aggs, &rendered, 16), Err(17));
    assert_eq!(counted(&aggs, &rendered, 60), Ok(21));
}
