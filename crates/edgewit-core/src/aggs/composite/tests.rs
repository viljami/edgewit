use serde_json::{Map, Value, json};

use super::{Composite, SourceSpec, collapse, compare};
use crate::aggs::request::{Agg, AggKind, Source};

fn spec(name: &str, descending: bool) -> SourceSpec {
    SourceSpec {
        name: name.to_owned(),
        kind: AggKind::Terms {
            size: 10,
            min_doc_count: 1,
            order: Vec::new(),
            options: Box::default(),
        },
        source: Source::default(),
        descending,
    }
}

fn object(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("an object: {value}");
    };
    map
}

fn composite(sources: Vec<SourceSpec>, size: usize, after: Option<Value>) -> Agg {
    Agg {
        name: "c".to_owned(),
        kind: AggKind::Composite(Box::new(Composite {
            sources,
            size,
            after: after.map(object),
            multi: None,
        })),
        source: Source::default(),
        subs: Vec::new(),
        meta: None,
    }
}

/// The rendered chain of a two-source composite: `k` over `a` and `b`, `n` below each.
fn chain() -> Map<String, Value> {
    object(json!({"c\u{1}composite": {"buckets": [
        {"key": "a", "doc_count": 2, "\u{1}composite": {"buckets": [
            {"key": 1, "doc_count": 1, "s": {"value": 1.0}},
            {"key": 3, "doc_count": 1, "s": {"value": 3.0}},
        ]}},
        {"key": "b", "doc_count": 1, "\u{1}composite": {"buckets": [
            {"key": 2, "doc_count": 1, "s": {"value": 2.0}},
        ]}},
    ]}}))
}

#[test]
fn the_chain_becomes_buckets_keyed_by_every_source() {
    let aggs = [composite(vec![spec("k", false), spec("n", false)], 2, None)];
    let mut rendered = chain();

    collapse(&aggs, &mut rendered).unwrap();

    assert_eq!(
        Value::Object(rendered),
        json!({"c": {
            "after_key": {"k": "a", "n": 3},
            "buckets": [
                {"key": {"k": "a", "n": 1}, "doc_count": 1, "s": {"value": 1.0}},
                {"key": {"k": "a", "n": 3}, "doc_count": 1, "s": {"value": 3.0}},
            ],
        }})
    );
}

#[test]
fn after_pages_past_its_key_and_desc_reverses_a_source() {
    let aggs = [composite(
        vec![spec("k", true), spec("n", false)],
        10,
        Some(json!({"k": "b", "n": 2})),
    )];
    let mut rendered = chain();

    collapse(&aggs, &mut rendered).unwrap();

    let keys: Vec<&Value> = rendered["c"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| &bucket["key"])
        .collect();
    assert_eq!(
        keys,
        [&json!({"k": "a", "n": 1}), &json!({"k": "a", "n": 3})]
    );
}

#[test]
fn after_must_name_every_source() {
    let aggs = [composite(
        vec![spec("k", false), spec("n", false)],
        10,
        Some(json!({"k": "a"})),
    )];
    let mut rendered = chain();

    let err = collapse(&aggs, &mut rendered).unwrap_err();

    assert_eq!(err.reason, "Missing value for [after.n]");
}

#[test]
fn no_documents_give_no_buckets_and_no_after_key() {
    let aggs = [composite(vec![spec("k", false)], 10, None)];
    let mut rendered = object(json!({"c\u{1}composite": {"buckets": []}}));

    collapse(&aggs, &mut rendered).unwrap();

    assert_eq!(Value::Object(rendered), json!({"c": {"buckets": []}}));
}

#[test]
fn numbers_compare_as_numbers_and_text_as_bytes() {
    let only = Composite {
        sources: vec![spec("x", false)],
        size: 10,
        after: None,
        multi: None,
    };
    let order =
        |a: Value, b: Value| compare(&only, &object(json!({"x": a})), &object(json!({"x": b})));
    assert_eq!(order(json!(9), json!(10)), std::cmp::Ordering::Less);
    assert_eq!(order(json!("B"), json!("a")), std::cmp::Ordering::Less);
}
