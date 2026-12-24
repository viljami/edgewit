use std::cmp::Ordering;

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Composite, SourceSpec, collapse, compare, value_order};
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
        missing: None,
        is_order_alone: false,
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

#[rstest]
#[case::every_source(json!({"k": "a", "n": 1}), None)]
#[case::too_few(json!({"k": "a"}), Some("[after] has 1 value(s) but [sources] has 2"))]
#[case::too_many(json!({"k": "a", "n": 1, "x": 1}), Some("[after] has 3 value(s) but [sources] has 2"))]
#[case::another_name(json!({"k": "a", "x": 1}), Some("Missing value for [after.n]"))]
#[case::nothing(json!({"k": "a", "n": null}), Some("Invalid value for [after.n], expected comparable, got [null]"))]
fn after_must_have_a_value_for_every_source(#[case] after: Value, #[case] why: Option<&str>) {
    let agg = composite(vec![spec("k", false), spec("n", false)], 10, Some(after));
    let AggKind::Composite(composite) = agg.kind else {
        panic!("a composite");
    };

    let refused = composite.check().err().map(|error| error.reason);

    assert_eq!(refused.as_deref(), why);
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

/// As `f64`s these are equal, which would put two rows in one, or leave one out of the next page.
#[rstest]
#[case::longs(json!(9_007_199_254_740_992_i64), json!(9_007_199_254_740_993_i64))]
#[case::past_a_long(json!(u64::MAX - 1), json!(u64::MAX))]
#[case::into_past_a_long(json!(i64::MAX), json!(1_u64 << 63))]
#[case::fractions(json!(1.5), json!(2))]
fn large_keys_are_told_apart(#[case] smaller: Value, #[case] larger: Value) {
    assert_eq!(value_order(Some(&smaller), Some(&larger)), Ordering::Less);
    assert_eq!(
        value_order(Some(&larger), Some(&smaller)),
        Ordering::Greater
    );
}
