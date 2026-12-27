//! What the fields of a `field_map` may have. The texts of the errors are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::json;

use super::*;

#[test]
fn a_field_map_is_read_with_its_objects() {
    let map = json!({"a": "b", "c": {"d": 5}});
    let expected = vec![
        ("a".to_owned(), Node::Into("b".to_owned())),
        (
            "c".to_owned(),
            Node::Within(vec![("d".to_owned(), Node::Into("5".to_owned()))]),
        ),
    ];
    assert_eq!(fields(map.as_object().unwrap()), expected);
}

const MISMATCH: &str = "[a] configuration doesn't match actual value type, configuration type is: java.lang.String, actual value type is: java.util.HashMap";

#[rstest]
#[case::missing(json!({}), None)]
#[case::null(json!({"a": null, "o": null}), None)]
#[case::text(json!({"a": "x", "o": "x"}), None)]
#[case::texts(json!({"a": ["x", ""]}), None)]
#[case::objects(json!({"o": [{"b": "x"}, {"c": 1}]}), None)]
#[case::object(json!({"o": {"b": "x"}}), None)]
#[case::number(json!({"a": 1}), Some("map type field [a] is neither string nor nested type, cannot process it"))]
#[case::null_in_list(json!({"a": ["x", null]}), Some("list type field [a] has null, cannot process it"))]
#[case::list_in_list(json!({"a": [["x"]]}), Some("list type field [a] is nested list type, cannot process it"))]
#[case::number_in_list(json!({"a": ["x", 1]}), Some("list type field [a] has non string value, cannot process it"))]
#[case::object_for_text(json!({"a": {"b": "x"}}), Some(MISMATCH))]
#[case::object_for_text_in_list(json!({"a": ["x", {"b": "x"}]}), Some(MISMATCH))]
#[case::within(json!({"o": {"b": 1}}), Some("map type field [b] is neither string nor nested type, cannot process it"))]
#[case::within_list(json!({"o": [{"b": 1}]}), Some("map type field [b] is neither string nor nested type, cannot process it"))]
fn only_texts_can_be_processed(#[case] document: Value, #[case] expected: Option<&str>) {
    let fields = fields(json!({"a": "v", "o": {"b": "w"}}).as_object().unwrap());
    let refused = check(document.as_object().unwrap(), &fields).err();
    assert_eq!(refused.map(|error| error.reason).as_deref(), expected);
}
