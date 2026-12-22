use rstest::rstest;
use serde_json::{Value, json};

use super::count;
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
    let body = json!({"aggs": aggs}).to_string();
    let node = json_tree::parse(&body).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let rendered = rendered.as_object().unwrap();
    assert_eq!(count(&request.aggs.unwrap(), rendered), expected);
}
