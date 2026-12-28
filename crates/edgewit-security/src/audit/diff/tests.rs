use rstest::rstest;

use super::{Json, diff};

#[rstest]
#[case::unchanged(r#"{"a": 1}"#, r#"{"a": 1}"#, "")]
#[case::replaced(
    r#"{"a": 1, "b": 2}"#,
    r#"{"a": 1, "b": 3}"#,
    r#"[{"op":"replace","path":"/b","value":3}]"#
)]
#[case::removed_and_added(
    r#"{"a": 1}"#,
    r#"{"b": 2}"#,
    r#"[{"op":"remove","path":"/a"},{"op":"add","path":"/b","value":2}]"#
)]
#[case::moved(
    r#"{"a": 1}"#,
    r#"{"b": 1}"#,
    r#"[{"op":"move","from":"/a","path":"/b"}]"#
)]
#[case::copied(
    r#"{"a": "x"}"#,
    r#"{"a": "x", "b": "x"}"#,
    r#"[{"op":"copy","from":"/a","path":"/b"}]"#
)]
#[case::copied_from_the_second_value_that_stays(
    r#"{"a": 1, "b": "x"}"#,
    r#"{"a": 1, "b": "x", "c": "x"}"#,
    r#"[{"op":"copy","from":"/b","path":"/c"}]"#
)]
#[case::last_of_an_array_replaced(
    r#"{"t": [1, 2]}"#,
    r#"{"t": [1, 3]}"#,
    r#"[{"op":"replace","path":"/t/1","value":3}]"#
)]
#[case::appended(
    r#"{"t": [1, 2]}"#,
    r#"{"t": [1, 2, 3]}"#,
    r#"[{"op":"add","path":"/t/2","value":3}]"#
)]
#[case::removed_from_array(
    r#"{"t": [1, 2, 3]}"#,
    r#"{"t": [1, 3]}"#,
    r#"[{"op":"remove","path":"/t/1"}]"#
)]
#[case::nested(
    r#"{"u": {"name": "a", "age": 3}}"#,
    r#"{"u": {"name": "b", "age": 3}}"#,
    r#"[{"op":"replace","path":"/u/name","value":"b"}]"#
)]
#[case::escaped_key(
    r#"{"a/b~c": 1}"#,
    r#"{"a/b~c": 2}"#,
    r#"[{"op":"replace","path":"/a~1b~0c","value":2}]"#
)]
#[case::type_changed(
    r#"{"a": [1]}"#,
    r#"{"a": {"b": 1}}"#,
    r#"[{"op":"replace","path":"/a","value":{"b":1}}]"#
)]
fn write_diffs(#[case] source: &str, #[case] target: &str, #[case] expected: &str) {
    let (source, target) = (Json::parse(source).unwrap(), Json::parse(target).unwrap());
    assert_eq!(diff(&source, &target, false), expected);
}

#[test]
fn a_delete_shows_the_removed_values() {
    let source = Json::parse(r#"{"a": 1, "b": "x"}"#).unwrap();
    assert_eq!(
        diff(&source, &Json::Object(Vec::new()), true),
        r#"[{"op":"remove","path":"/a","value":1},{"op":"remove","path":"/b","value":"x"}]"#
    );
}

#[test]
fn a_new_document_is_added_field_by_field() {
    let target = Json::parse(r#"{"b": 2, "a": 1}"#).unwrap();
    assert_eq!(
        diff(&Json::Object(Vec::new()), &target, false),
        r#"[{"op":"add","path":"/b","value":2},{"op":"add","path":"/a","value":1}]"#
    );
}
