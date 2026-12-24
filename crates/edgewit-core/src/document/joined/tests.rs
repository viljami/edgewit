use rstest::rstest;
use serde_json::{Value, json};

use super::Routed;
use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
};

fn checked(value: &Value, routed: Routed<'_>) -> Result<(), IndexError> {
    let mut meta = IndexMeta::new("i").unwrap();
    let relations = json!({"q": "a", "a": "v"});
    let mappings = json!({"properties": {"j": {"type": "join", "relations": relations}}});
    meta.mappings = Mappings::parse(&mappings).unwrap();
    let mut rules = Rules::of(&meta);
    rules.routed = routed;
    let document = json!({"j": value, "n": 1});
    check(&rules, "1", document.as_object().unwrap())
}

#[rstest]
#[case::parent(json!("q"), None)]
#[case::child(json!({"name": "a", "parent": "1"}), Some("1"))]
#[case::child_of_a_number(json!({"name": "v", "parent": 1}), Some("1"))]
fn relations_of_the_field_are_taken(#[case] value: Value, #[case] routing: Option<&str>) {
    checked(&value, Routed::By(routing)).unwrap();
}

#[rstest]
#[case::no_routing(json!({"name": "a", "parent": "1"}), None, "[routing] is missing for join field [j]")]
#[case::no_parent(json!("a"), Some("1"), "[parent] is missing for join field [j]")]
#[case::unknown(json!("x"), Some("1"), "unknown join name [x] for field [j]")]
#[case::unknown_key(json!({"name": "q", "id": "1"}), None, "unknown field name [id] in join field [j]")]
#[case::no_name(json!({"parent": "1"}), Some("1"), "Cannot invoke \"String.equals(Object)\" because \"name\" is null")]
#[case::number(json!(5), None, "[null] expected START_OBJECT or VALUE_STRING but was: VALUE_NUMBER")]
fn others_are_refused(#[case] value: Value, #[case] routing: Option<&str>, #[case] cause: &str) {
    let error = checked(&value, Routed::By(routing)).unwrap_err();

    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    assert_eq!(error.reason, "failed to parse");
    assert_eq!(error.detail.unwrap().caused_by.unwrap().reason, cause);
}

#[test]
fn a_document_has_one_relation() {
    let error = checked(&json!(["q", "q"]), Routed::By(None)).unwrap_err();

    assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(
        error.reason,
        "DocValuesField \"j#q\" appears more than once in this document (only one value is allowed per field)"
    );
}

/// The part of a document that an update brings may leave out what the document has.
#[test]
fn a_part_is_checked_when_the_document_is_whole() {
    checked(&json!({"parent": "1"}), Routed::Part).unwrap();
}
