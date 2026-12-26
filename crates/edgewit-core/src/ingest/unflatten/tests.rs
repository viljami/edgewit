//! Which names stand for objects.

use rstest::rstest;
use serde_json::json;

use super::*;

fn mapped(value: &Value) -> Result<Value, String> {
    let given = value.as_object().unwrap().clone();
    map(given).map(Value::Object).map_err(|error| error.reason)
}

#[rstest]
#[case::plain(json!({"a": {"b": [1, "x.y"]}}), false, json!({"a": {"b": [1, "x.y"]}}))]
#[case::dots(json!({"a.b.c": 1}), true, json!({"a": {"b": {"c": 1}}}))]
#[case::within(json!({"a": {"b.c": 1}}), true, json!({"a": {"b": {"c": 1}}}))]
#[case::in_a_list(json!({"a": [[{"b.c": 1}], 2]}), true, json!({"a": [[{"b": {"c": 1}}], 2]}))]
#[case::joined(json!({"a": {"b": 1, "d": {"e": 1}}, "a.c": 2, "a.d": {"f": 3}}), true, json!({"a": {"b": 1, "c": 2, "d": {"e": 1, "f": 3}}}))]
#[case::replaced(json!({"a": {"b": 1}, "a.b": 2}), true, json!({"a": {"b": 2}}))]
fn a_name_with_dots_is_an_object(#[case] given: Value, #[case] has: bool, #[case] expected: Value) {
    assert_eq!(has_dots(given.as_object().unwrap()), has);
    assert_eq!(mapped(&given).unwrap(), expected);
}

#[rstest]
#[case::empty(json!({"a": {" ": 1}}), "Field name cannot be null or empty")]
#[case::between(json!({"a..b": 1}), "Field name 'a..b' contains invalid dot usage")]
#[case::last(json!({"a.": 1}), "Field name 'a.' contains invalid dot usage")]
#[case::value_and_object(json!({"a": 1, "a.b": 1}), "field [a] of [a.b] is of type [java.lang.Integer], not an object")]
fn a_name_that_is_none_is_refused(#[case] given: Value, #[case] expected: &str) {
    assert!(has_dots(given.as_object().unwrap()), "it is looked at");
    assert_eq!(mapped(&given).unwrap_err(), expected);
}

#[test]
fn a_name_does_not_stand_for_too_many_objects() {
    let named = |parts: usize| json!({vec!["a"; parts].join("."): 1});
    assert!(mapped(&named(MAX_DEPTH)).is_ok());
    let refused = mapped(&named(MAX_DEPTH + 1)).unwrap_err();
    assert_eq!(
        refused,
        "a field name with more than 100 parts cannot be processed"
    );
}
