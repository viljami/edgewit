use rstest::rstest;
use serde_json::{Map, Value, json};

use super::*;
use crate::error::told::told;

/// The `_source` of a search body.
fn parse(source: &Value) -> Result<SourceFilter, IndexError> {
    let body = json!({"_source": source}).to_string();
    let node = crate::json_tree::parse(&body).unwrap();
    SourceFilter::parse(&node.fields().unwrap()[0])
}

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
    let filter = parse(&filter).unwrap();
    assert_eq!(Value::Object(filter.apply(source())), expected);
}

#[test]
fn false_disables_the_source() {
    let filter = parse(&json!(false)).unwrap();
    assert!(!filter.enabled);
}

#[test]
fn a_pattern_cannot_be_both_included_and_excluded() {
    let error = parse(&json!({"includes": "a", "excludes": "a"})).unwrap_err();
    assert_eq!(
        error.reason,
        "The same entry [a] cannot be both included and excluded in _source."
    );
}

#[rstest]
#[case::disabled(json!(false))]
#[case::both(json!({"includes": ["b"], "excludes": ["b.d"]}))]
fn a_filter_reads_back_from_its_value(#[case] asked: Value) {
    let filter = parse(&asked).unwrap();
    assert_eq!(filter.as_value(), asked);
    assert_eq!(parse(&filter.as_value()).unwrap(), filter);
}

#[rstest]
#[case::number(json!(1), "parsing_exception@1:12 Expected one of [VALUE_BOOLEAN, VALUE_STRING, START_ARRAY, START_OBJECT] but found [VALUE_NUMBER]")]
#[case::null(json!(null), "parsing_exception@1:12 Unknown key for a VALUE_NULL in [_source].")]
#[case::number_in_a_list(json!(["a", 1]), "parsing_exception@1:17 Unknown key for a VALUE_NUMBER in [null].")]
#[case::unknown(json!({"bogus": ["a"]}), "parsing_exception@1:21 Unknown key for a START_ARRAY in [bogus].")]
#[case::no_includes(json!({"includes": null}), "parsing_exception@1:24 Unknown key for a VALUE_NULL in [includes].")]
#[case::object_in_excludes(json!({"excludes": [{}]}), "parsing_exception@1:25 Unknown key for a START_OBJECT in [null].")]
fn other_shapes_are_refused(#[case] source: Value, #[case] expected: &str) {
    assert_eq!(told(&parse(&source).unwrap_err()), expected);
}

#[rstest]
#[case::text(json!("a"), json!({"includes": ["a"], "excludes": []}))]
#[case::false_as_text(json!("false"), json!(false))]
#[case::true_as_text(json!("true"), json!({"includes": [], "excludes": []}))]
#[case::null(json!(null), json!({"includes": [], "excludes": []}))]
#[case::numbers(json!([1, true]), json!({"includes": ["1", "true"], "excludes": []}))]
#[case::both_names(
    json!({"includes": ["a"], "include": "b", "exclude": "c"}),
    json!({"includes": ["b", "a"], "excludes": ["c"]})
)]
fn a_document_of_mget_takes_more(#[case] source: Value, #[case] expected: Value) {
    assert_eq!(
        SourceFilter::of_document(&source).unwrap().as_value(),
        expected
    );
}

#[rstest]
#[case::number(json!(1), "parse_exception illegal type for _source: [VALUE_NUMBER]")]
#[case::unknown(json!({"bogus": 1}), "parse_exception unexpected token while parsing source settings")]
#[case::null(json!({"includes": null}), "parse_exception unexpected token while parsing source settings")]
#[case::list(json!([["a"]]), "parse_exception unexpected token while parsing source settings")]
fn a_document_of_mget_refuses(#[case] source: Value, #[case] expected: &str) {
    let refused = SourceFilter::of_document(&source).unwrap_err();
    assert_eq!(told(&refused), expected);
}

#[rstest]
#[case::inside(&["l.x"], json!([{"w": 1}]))]
#[case::by_the_start_of_its_name(&["l.x*"], json!([{"w": 1}]))]
#[case::by_a_wildcard(&["*x"], json!([{"w": 1}]))]
#[case::maybe_inside(&["l*q"], json!([{"x": 1}, {"w": 1, "x": 2}]))]
#[case::another_field(&["la.x"], json!([{"x": 1}, {"w": 1, "x": 2}, {}]))]
#[case::another_start(&["k*"], json!([{"x": 1}, {"w": 1, "x": 2}, {}]))]
fn an_exclude_takes_out_the_objects_it_leaves_empty(
    #[case] excludes: &[&str],
    #[case] expected: Value,
) {
    let document = json!({"l": [{"x": 1}, {"x": 2, "w": 1}, {}]});
    let filter = parse(&json!({ "excludes": excludes })).unwrap();
    let Value::Object(document) = document else {
        panic!("an object");
    };
    assert_eq!(filter.apply(document)["l"], expected);
}
