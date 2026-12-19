//! `remove`, `remove_by_pattern`, `rename`, `copy` and `dot_expander`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::one(json!({"remove": {"field": "a"}}), json!({"a": 1, "b": 2}), Ok(json!({"b": 2})))]
#[case::list_with_template(json!({"remove": {"field": ["a", "{{n}}"]}}), json!({"a": 1, "b": 2, "n": "b"}), Ok(json!({"n": "b"})))]
#[case::missing(json!({"remove": {"field": "q"}}), json!({}), Err("field [q] doesn't exist"))]
#[case::ignore_missing(json!({"remove": {"field": "q", "ignore_missing": true}}), json!({}), Ok(json!({})))]
#[case::index(json!({"remove": {"field": "_index"}}), json!({}), Err("cannot remove metadata field [_index]"))]
#[case::exclude(json!({"remove": {"exclude_field": "a"}}), json!({"a": 1, "b": 2, "_x": 3}), Ok(json!({"a": 1})))]
#[case::by_pattern(json!({"remove_by_pattern": {"field_pattern": ["a*"]}}), json!({"a": 1, "ab": 2, "b": 3}), Ok(json!({"b": 3})))]
#[case::by_exclude_pattern(json!({"remove_by_pattern": {"exclude_field_pattern": "a*"}}), json!({"a": 1, "ab": 2, "b": 3}), Ok(json!({"a": 1, "ab": 2})))]
#[case::rename(json!({"rename": {"field": "a", "target_field": "c.d"}}), json!({"a": 1}), Ok(json!({"c": {"d": 1}})))]
#[case::rename_onto(json!({"rename": {"field": "a", "target_field": "b"}}), json!({"a": 1, "b": 2}), Err("field [b] already exists"))]
#[case::rename_override(json!({"rename": {"field": "a", "target_field": "b", "override_target": true}}), json!({"a": 1, "b": 2}), Ok(json!({"b": 1})))]
#[case::rename_missing(json!({"rename": {"field": "q", "target_field": "b"}}), json!({}), Err("field [q] doesn't exist"))]
#[case::copy(json!({"copy": {"source_field": "a", "target_field": "c"}}), json!({"a": {"x": 1}}), Ok(json!({"a": {"x": 1}, "c": {"x": 1}})))]
#[case::copy_remove(json!({"copy": {"source_field": "a", "target_field": "c", "remove_source": true}}), json!({"a": 1}), Ok(json!({"c": 1})))]
#[case::copy_onto(json!({"copy": {"source_field": "a", "target_field": "b"}}), json!({"a": 1, "b": 2}), Err("target field [b] already exists"))]
#[case::copy_missing(json!({"copy": {"source_field": "q", "target_field": "b"}}), json!({}), Err("source field [q] doesn't exist"))]
#[case::copy_same(json!({"copy": {"source_field": "a", "target_field": "a"}}), json!({"a": 1}), Err("source field path and target field path cannot be same"))]
#[case::expand(json!({"dot_expander": {"field": "a.b"}}), json!({"a.b": 1, "a": {"c": 2}}), Ok(json!({"a": {"b": 1, "c": 2}})))]
#[case::expand_merge(json!({"dot_expander": {"field": "a.b"}}), json!({"a.b": 1, "a": {"b": 2}}), Ok(json!({"a": {"b": [2, 1]}})))]
#[case::expand_all(json!({"dot_expander": {"field": "*"}}), json!({"a.b": 1, "c.d.e": 2, "f": 3}), Ok(json!({"a": {"b": 1}, "c": {"d": {"e": 2}}, "f": 3})))]
#[case::expand_path(json!({"dot_expander": {"field": "b.c", "path": "a"}}), json!({"a": {"b.c": 1}}), Ok(json!({"a": {"b": {"c": 1}}})))]
#[case::expand_onto_value(json!({"dot_expander": {"field": "a.b"}}), json!({"a.b": 1, "a": 2}), Err("cannot expend [a.b], because [a] is not an object field, but a value field"))]
fn fields_move_as_opensearch_moves_them(
    #[case] processor: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(run(&processor, &source), expected.map_err(str::to_owned));
}

#[rstest]
#[case(json!({"remove": {}}), "[field] either field or exclude_field must be set")]
#[case(json!({"remove_by_pattern": {}}), "[field_pattern] either field_pattern or exclude_field_pattern must be set")]
#[case(json!({"remove_by_pattern": {"field_pattern": ["a*", "_*"]}}), "[field_pattern] Validation Failed: 1: field_pattern [_*] must not start with '_';")]
#[case(json!({"dot_expander": {"field": "ab"}}), "[field] field does not contain a dot")]
fn wrong_options_are_refused(#[case] processor: Value, #[case] reason: &str) {
    assert_eq!(refusal(&processor), reason);
}
