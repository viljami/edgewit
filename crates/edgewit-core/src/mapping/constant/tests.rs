use rstest::rstest;
use serde_json::{Value, json};

use super::misfit;
use crate::mapping::{FieldType, Mappings};

fn constant(value: &str) -> Value {
    json!({"type": "constant_keyword", "value": value})
}

fn mappings() -> Mappings {
    let properties = json!({
        "c": constant("a"),
        "k": {"type": "keyword"},
        "o": {"properties": {"c": constant("b")}},
        "t": {"type": "text", "fields": {"c": constant("c")}},
        "n": {"type": "nested", "properties": {"c": constant("d"), "o": {"properties": {"c": constant("e")}}}},
    });
    Mappings::parse(&json!({ "properties": properties })).unwrap()
}

#[test]
fn a_constant_in_a_nested_object_is_no_document_s() {
    let mappings = mappings();
    let all: Vec<_> = mappings.constants().collect();
    assert_eq!(all, [("c", "a"), ("o.c", "b"), ("t.c", "c")]);
}

#[rstest]
#[case::constant(FieldType::Keyword, "c", Some("a"))]
#[case::keyword(FieldType::Keyword, "k", None)]
#[case::another_type(FieldType::Long, "c", None)]
fn only_a_constant_has_a_value(
    #[case] field: FieldType,
    #[case] path: &str,
    #[case] expected: Option<&str>,
) {
    assert_eq!(mappings().constant(&field, path), expected);
}

#[rstest]
#[case::same(json!("5"), None)]
#[case::same_as_a_number(json!(5), None)]
#[case::other(json!("6"), Some("constant keyword field [c] must have a value of [5]"))]
#[case::null(json!(null), Some("constant keyword field [c] must have a value"))]
fn a_document_repeats_the_value_or_leaves_it_out(#[case] given: Value, #[case] why: Option<&str>) {
    let error = misfit("c", "5", &given).map(|error| error.reason);
    assert_eq!(error.as_deref(), why);
}

#[rstest]
#[case::no_value(json!({}), "Field [c] is missing required parameter [value]")]
#[case::a_number(json!({"value": 5}), "Field [c] is expected to be a string value")]
#[case::another(json!({"value": "a", "index": false}), "[index : false]")]
fn only_a_text_and_nothing_else_is_taken(#[case] mut field: Value, #[case] reason: &str) {
    field["type"] = json!("constant_keyword");
    let refused = Mappings::parse(&json!({"properties": {"c": field}})).unwrap_err();
    assert!(refused.reason.contains(reason), "{}", refused.reason);
}

#[test]
fn a_mapping_shows_the_constant() {
    let shown = &mappings().render()["properties"]["c"];
    assert_eq!(*shown, constant("a"));
}
