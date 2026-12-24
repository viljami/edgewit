use serde_json::{Map, Value, json};

use super::{MultiTerms, parse, render};
use crate::{
    aggs::{
        composite::Row,
        request::{AggKind, Order},
    },
    error::ErrorKind,
    json_tree,
};

fn object(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("an object: {value}");
    };
    map
}

/// A chain row: the place of each value, the values by position, and the bucket's count.
fn row(places: [usize; 2], key: &[Value], count: u64) -> Row {
    let key = key
        .iter()
        .enumerate()
        .map(|(number, value)| (number.to_string(), value.clone()))
        .collect();
    Row {
        places: places.into(),
        key,
        rest: object(json!({"doc_count": count})),
    }
}

fn multi(size: usize, min_doc_count: u64, order: Vec<Order>) -> MultiTerms {
    MultiTerms {
        size,
        min_doc_count,
        order,
    }
}

#[test]
fn buckets_go_largest_first_then_by_key_with_the_rest_counted() {
    let rows = vec![
        row([1, 1], &[json!("b"), json!(404)], 1),
        row([0, 0], &[json!("a"), json!(200)], 2),
        row([1, 0], &[json!("b"), json!(200)], 1),
        row([2, 0], &[json!("c"), json!(500)], 1),
    ];
    let out = render(
        &multi(3, 1, vec![Order::Count { ascending: false }]),
        2,
        rows,
        0,
    );
    assert_eq!(
        Value::Object(out),
        json!({
            "doc_count_error_upper_bound": 0,
            "sum_other_doc_count": 1,
            "buckets": [
                {"key": ["a", 200], "key_as_string": "a|200", "doc_count": 2},
                {"key": ["b", 200], "key_as_string": "b|200", "doc_count": 1},
                {"key": ["b", 404], "key_as_string": "b|404", "doc_count": 1}
            ]
        })
    );
}

#[test]
fn key_order_and_min_doc_count_apply() {
    let rows = vec![
        row([0, 0], &[json!("a"), json!(1)], 3),
        row([1, 0], &[json!("b"), json!(1)], 2),
        row([2, 0], &[json!("c"), json!(1)], 1),
    ];
    let out = render(
        &multi(10, 2, vec![Order::Key { ascending: false }]),
        2,
        rows,
        0,
    );
    let keys: Vec<&Value> = out["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| &bucket["key_as_string"])
        .collect();
    assert_eq!(keys, [&json!("b|1"), &json!("a|1")]);
    assert_eq!(out["sum_other_doc_count"], json!(0));
}

/// `05/01/2026` is before `04/02/2026`.
#[test]
fn equal_counts_go_by_the_values_not_by_their_texts() {
    let rows = vec![
        row([1, 0], &[json!("04/02/2026"), json!(1)], 1),
        row([0, 0], &[json!("05/01/2026"), json!(1)], 1),
    ];
    let out = render(
        &multi(1, 1, vec![Order::Count { ascending: false }]),
        2,
        rows,
        0,
    );
    assert_eq!(out["buckets"][0]["key"], json!(["05/01/2026", 1]));
}

#[test]
fn one_term_is_refused_as_opensearch_refuses_it() {
    let node = json_tree::parse(r#"{"terms":[{"field":"k"}]}"#).unwrap();
    let error = parse("m", &node).unwrap_err();
    assert_eq!(error.kind, ErrorKind::XContentParseException);
    assert!(
        error
            .reason
            .ends_with("] [multi_terms] failed to parse field [terms]"),
        "{}",
        error.reason
    );
    let cause = error.detail.and_then(|detail| detail.caused_by).unwrap();
    assert_eq!(
        (cause.kind, cause.reason.as_str()),
        (
            ErrorKind::IllegalArgumentException,
            "multi term aggregation must has at least 2 terms. Found [1] in [m] Use terms aggregation for \
             single term aggregation"
        )
    );
}

#[test]
fn the_terms_become_a_chain_of_terms_sources() {
    let node = json_tree::parse(r#"{"terms":[{"field":"k"},{"field":"s","missing":0}],"size":3}"#)
        .unwrap();
    let AggKind::Composite(composite) = parse("m", &node).unwrap() else {
        panic!("a chain");
    };
    let names: Vec<&str> = composite
        .sources
        .iter()
        .map(|source| source.name.as_str())
        .collect();
    assert_eq!(names, ["0", "1"]);
    assert_eq!(composite.multi.unwrap().size, 3);
}
