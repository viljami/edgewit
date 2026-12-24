use rstest::rstest;

use super::*;
use crate::{json_tree, search::request::sort};

/// What the parameters `body` of an entry say of objects.
fn parsed(body: &str) -> Result<Option<Among>, IndexError> {
    let node = json_tree::parse(&format!(r#"{{"sort": {{"f": {body}}}}}"#)).unwrap();
    let mut specs = sort::parse(&node.fields().unwrap()[0])?;
    Ok(specs.remove(0).among)
}

fn matching(value: &str) -> Query {
    query::parse(&json_tree::parse(&format!(r#"{{"term": {{"k": "{value}"}}}}"#)).unwrap()).unwrap()
}

#[test]
fn both_ways_say_the_same() {
    let expected = Among {
        path: Some("o".to_owned()),
        filter: Some(matching("a")),
        ..Among::default()
    };
    let new = r#"{"nested": {"path": "o", "filter": {"term": {"k": "a"}}}}"#;
    let old = r#"{"nested_path": "o", "nested_filter": {"term": {"k": "a"}}}"#;
    assert_eq!(parsed(new).unwrap(), Some(expected.clone()));
    assert_eq!(parsed(old).unwrap(), Some(expected));
}

#[test]
fn a_filter_without_a_path_says_nothing() {
    let filter = r#"{"nested_filter": {"term": {"k": "a"}}}"#;
    assert_eq!(parsed(filter).unwrap(), None);
    assert_eq!(parsed("{}").unwrap(), None);
}

#[test]
fn levels_and_how_many_count() {
    let body = r#"{"nested": {"path": "o", "max_children": 2, "nested":
        {"path": "o.p", "filter": {"term": {"k": "b"}}}}}"#;
    let inner = Among {
        path: Some("o.p".to_owned()),
        filter: Some(matching("b")),
        ..Among::default()
    };
    let expected = Among {
        path: Some("o".to_owned()),
        filter: None,
        max_children: Some(2),
        nested: Some(Box::new(inner)),
    };
    assert_eq!(parsed(body).unwrap(), Some(expected));
}

#[rstest]
#[case::cut("1.9", 1)]
#[case::text("\"3\"", 3)]
#[case::negative("-1", 0)]
fn how_many_objects_count(#[case] given: &str, #[case] expected: usize) {
    let body = format!(r#"{{"nested": {{"path": "o", "max_children": {given}}}}}"#);
    assert_eq!(parsed(&body).unwrap().unwrap().max_children, Some(expected));
}

/// The error names the place where the parser was, and has the reason as its cause.
#[rstest]
#[case::no_object(
    r#"{"nested": {"nested": 1}}"#,
    "[1:38] [field_sort] failed to parse field [nested]",
    "malformed nested sort format, must start with an object"
)]
#[case::unknown(
    r#"{"nested": {"filters": 1}}"#,
    "[1:39] [field_sort] failed to parse field [nested]",
    "malformed nested sort format, unknown field name [filters]"
)]
#[case::path(
    r#"{"nested": {"path": []}}"#,
    "[1:36] [field_sort] failed to parse field [nested]",
    "Can't get text on a START_ARRAY at 1:36"
)]
#[case::count(
    r#"{"nested": {"max_children": "x"}}"#,
    "[1:44] [field_sort] failed to parse field [nested]",
    "For input string: \"x\""
)]
#[case::count_true(
    r#"{"nested": {"max_children": true}}"#,
    "[1:44] [field_sort] failed to parse field [nested]",
    "Current token (VALUE_TRUE) not numeric, cannot use numeric value accessors"
)]
#[case::filter(
    r#"{"nested": {"filter": {"nope": {}}}}"#,
    "[1:47] [field_sort] failed to parse field [nested]",
    "Expected nested_filter element."
)]
#[case::empty_filter(
    r#"{"nested": {"filter": {}}}"#,
    "[1:39] [field_sort] failed to parse field [nested]",
    "Expected nested_filter element."
)]
#[case::path_and_nested(
    r#"{"nested_path": "o", "nested": {"path": "o"}}"#,
    "[1:59] [field_sort] failed to parse field [nested]",
    "Setting both nested_path/nested_filter and nested not allowed"
)]
#[case::filter_and_nested(
    r#"{"nested_filter": {"match_all": {}}, "nested": {"path": "o"}}"#,
    "[1:75] [field_sort] failed to parse field [nested]",
    "Setting both nested_path/nested_filter and nested not allowed"
)]
#[case::nested_and_path(
    r#"{"nested": {"path": "o"}, "nested_path": "o"}"#,
    "[1:57] [field_sort] failed to parse field [nested_path]",
    "Setting both nested_path/nested_filter and nested not allowed"
)]
#[case::nested_and_filter(
    r#"{"nested": {"path": "o"}, "nested_filter": {"match_all": {}}}"#,
    "[1:75] [field_sort] failed to parse field [nested_filter]",
    "Setting both nested_path/nested_filter and nested not allowed"
)]
fn what_it_cannot_read_is_refused(#[case] body: &str, #[case] reason: &str, #[case] cause: &str) {
    let err = parsed(body).unwrap_err();
    assert_eq!(err.kind, ErrorKind::XContentParseException);
    let caused_by = err.detail.unwrap().caused_by.unwrap();
    assert_eq!(
        (err.reason.as_str(), caused_by.reason.as_str()),
        (reason, cause)
    );
}

#[rstest]
#[case::nested(
    r#"{"nested": "o"}"#,
    "[1:27] [field_sort] nested doesn't support values of type: VALUE_STRING"
)]
#[case::path(
    r#"{"nested_path": 1}"#,
    "[1:32] [field_sort] nested_path doesn't support values of type: VALUE_NUMBER"
)]
#[case::filter(
    r#"{"nested_filter": []}"#,
    "[1:34] [field_sort] nested_filter doesn't support values of type: START_ARRAY"
)]
fn another_type_is_refused(#[case] body: &str, #[case] reason: &str) {
    assert_eq!(parsed(body).unwrap_err().reason, reason);
}
