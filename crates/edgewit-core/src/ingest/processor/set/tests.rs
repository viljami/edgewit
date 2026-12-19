//! `set` and `append`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::template(json!({"field": "a", "value": "{{b}}-x"}), json!({"b": "B"}), json!({"a": "B-x", "b": "B"}))]
#[case::field_template(json!({"field": "{{b}}", "value": 1}), json!({"b": "dyn"}), json!({"b": "dyn", "dyn": 1}))]
#[case::nested_value(json!({"field": "a.b", "value": {"x": "{{n}}", "y": ["{{n}}", 3]}}), json!({"n": 1}), json!({"n": 1, "a": {"b": {"x": "1", "y": ["1", 3]}}}))]
#[case::no_override(json!({"field": "a", "value": 2, "override": false}), json!({"a": 1}), json!({"a": 1}))]
#[case::no_override_null(json!({"field": "a", "value": 2, "override": false}), json!({"a": null}), json!({"a": 2}))]
#[case::ignore_empty(json!({"field": "a", "value": "{{missing}}", "ignore_empty_value": true}), json!({}), json!({}))]
#[case::copy_from(json!({"field": "a", "copy_from": "b"}), json!({"b": {"c": 1}}), json!({"a": {"c": 1}, "b": {"c": 1}}))]
fn set_writes_the_value(#[case] options: Value, #[case] source: Value, #[case] expected: Value) {
    assert_eq!(run(&json!({"set": options}), &source), Ok(expected));
}

#[test]
fn set_needs_a_value_or_copy_from_but_not_both() {
    assert_eq!(
        refusal(&json!({"set": {"field": "a"}})),
        "[value] required property is missing"
    );
    assert_eq!(
        refusal(&json!({"set": {"field": "a", "value": 1, "copy_from": "b"}})),
        "[copy_from] cannot set both `copy_from` and `value` in the same processor"
    );
    assert_eq!(
        refusal(&json!({"set": {"value": 1}})),
        "[field] required property is missing"
    );
}

#[rstest]
#[case::to_single(json!({"field": "a", "value": ["b", "a"]}), json!({"a": "a"}), json!({"a": ["a", "b", "a"]}))]
#[case::no_duplicates(json!({"field": "a", "value": ["b", "a"], "allow_duplicates": false}), json!({"a": "a"}), json!({"a": ["a", "b"]}))]
#[case::missing(json!({"field": "a", "value": "{{n}}"}), json!({"n": 1}), json!({"a": ["1"], "n": 1}))]
fn append_adds_to_a_list(#[case] options: Value, #[case] source: Value, #[case] expected: Value) {
    assert_eq!(run(&json!({"append": options}), &source), Ok(expected));
}
