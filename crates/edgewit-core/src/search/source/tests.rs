use rstest::rstest;
use serde_json::{Map, Value, json};

use super::*;

fn source() -> Map<String, Value> {
    json!({"a": 1, "b": {"c": 2, "d": 3}, "e": 4})
        .as_object()
        .unwrap()
        .clone()
}

#[rstest]
#[case::include_one(json!("a"), json!({"a": 1}))]
#[case::include_nested(json!(["b.c"]), json!({"b": {"c": 2}}))]
#[case::include_glob(json!("b.*"), json!({"b": {"c": 2, "d": 3}}))]
#[case::exclude(json!({"excludes": ["b", "e"]}), json!({"a": 1}))]
#[case::both(json!({"includes": "b", "excludes": "b.d"}), json!({"b": {"c": 2}}))]
fn filters_keep_what_the_patterns_select(#[case] filter: Value, #[case] expected: Value) {
    let filter = SourceFilter::parse(&filter).unwrap();
    assert_eq!(Value::Object(filter.apply(source())), expected);
}

#[test]
fn false_disables_the_source() {
    let filter = SourceFilter::parse(&json!(false)).unwrap();
    assert!(!filter.enabled);
}

#[test]
fn a_pattern_cannot_be_both_included_and_excluded() {
    let error = SourceFilter::parse(&json!({"includes": "a", "excludes": "a"})).unwrap_err();
    assert_eq!(
        error.reason,
        "The same entry [a] cannot be both included and excluded in _source."
    );
}

#[rstest]
#[case::disabled(json!(false))]
#[case::both(json!({"includes": ["b"], "excludes": ["b.d"]}))]
fn a_filter_reads_back_from_its_value(#[case] asked: Value) {
    let filter = SourceFilter::parse(&asked).unwrap();
    assert_eq!(filter.as_value(), asked);
    assert_eq!(SourceFilter::parse(&filter.as_value()).unwrap(), filter);
}
