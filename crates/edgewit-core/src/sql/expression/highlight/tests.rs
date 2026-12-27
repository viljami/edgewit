use rstest::rstest;
use serde_json::{Value, json};

use super::parts;

#[rstest]
#[case::field("t", json!(["<em>a</em>"]))]
#[case::field_with_a_dot("u.raw", json!(["c"]))]
#[case::field_not_found("v", Value::Null)]
#[case::pattern("u*", json!({"u": ["b"], "u.raw": ["c"]}))]
#[case::every("*", json!({"t": ["<em>a</em>"], "u": ["b"], "u.raw": ["c"]}))]
#[case::pattern_not_found("v*", Value::Null)]
fn a_hit_has_the_parts_of_its_fields(#[case] field: &str, #[case] expected: Value) {
    let found = json!({"t": ["<em>a</em>"], "u": ["b"], "u.raw": ["c"]});

    assert_eq!(parts(field, found), expected);
}

#[test]
fn a_hit_without_highlights_has_none() {
    assert_eq!(parts("*", Value::Null), Value::Null);
}
