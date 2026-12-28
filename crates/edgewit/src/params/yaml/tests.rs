use rstest::rstest;
use serde_json::{Value, json};

use super::document;

#[rstest]
#[case::fields(json!({"a": 1, "b": "x", "c": true, "d": null, "e": 1.5}), "a: 1\nb: \"x\"\nc: true\nd: null\ne: 1.5\n")]
#[case::inside(json!({"a": {"b": {"c": 1}}, "d": 2}), "a:\n  b:\n    c: 1\nd: 2\n")]
#[case::list(json!({"a": [1, "x"], "b": 2}), "a:\n- 1\n- \"x\"\nb: 2\n")]
#[case::list_inside(json!({"a": {"b": [1, 2]}}), "a:\n  b:\n  - 1\n  - 2\n")]
#[case::objects(json!([{"a": 1, "b": [2]}, {}, {"c": {}}]), "- a: 1\n  b:\n  - 2\n- {}\n- c: {}\n")]
#[case::lists(json!([[1, 2], [3, [4]], []]), "- - 1\n  - 2\n- - 3\n  - - 4\n- []\n")]
#[case::an_object_in_an_object_in_a_list(json!([{"a": {"b": 1, "c": 2}}]), "- a:\n    b: 1\n    c: 2\n")]
#[case::texts(json!(["", "a\nb", "say \"hi\" \\"]), "- \"\"\n- \"a\\nb\"\n- \"say \\\"hi\\\" \\\\\"\n")]
#[case::signs(json!(["é\u{85}\u{2028}\u{feff}\u{7f}"]), "- \"é\\u0085\\u2028\\ufeff\\u007f\"\n")]
#[case::numbers(json!([1e30, 1.5e-7, -3]), "- 1.0E+30\n- 1.5E-7\n- -3\n")]
fn json_becomes_yaml(#[case] value: Value, #[case] lines: &str) {
    assert_eq!(document(&value), format!("---\n{lines}"));
}

#[rstest]
#[case::plain("node.total", "node.total: 1")]
#[case::underscore("_index", "_index: 1")]
#[case::path("a/b-c", "a/b-c: 1")]
#[case::a_flag("No", "\"No\": 1")]
#[case::a_letter_that_is_a_flag("n", "\"n\": 1")]
#[case::a_number("12", "\"12\": 1")]
#[case::empty("", "\"\": 1")]
#[case::colon("a: b", "\"a: b\": 1")]
#[case::comment("#a", "\"#a\": 1")]
fn a_name_is_quoted_where_it_could_be_something_else(#[case] name: &str, #[case] line: &str) {
    assert_eq!(document(&json!({ name: 1 })), format!("---\n{line}\n"));
}

#[rstest]
#[case::longest(128, "", ": 1")]
#[case::longer(129, "? \"", "\"\n: 1")]
fn a_long_name_has_a_line_of_its_own(
    #[case] length: usize,
    #[case] before: &str,
    #[case] after: &str,
) {
    let name = "x".repeat(length);
    let expected = format!("---\n{before}{name}{after}\n");
    assert_eq!(document(&json!({ name: 1 })), expected);
}

#[rstest]
#[case::nothing(json!({}), "--- {}\n")]
#[case::a_text(json!("a"), "--- \"a\"\n")]
fn a_value_alone_stays_on_the_first_line(#[case] value: Value, #[case] expected: &str) {
    assert_eq!(document(&value), expected);
}
