//! Which aliases a mapping may have, and what an update may do to one.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    error::{ErrorKind, IndexError},
    mapping::{FieldType, MappingUpdate, Mappings},
};

/// The mappings of `properties`, checked.
fn mapped(properties: &Value) -> Result<Mappings, IndexError> {
    let mappings = Mappings::parse(&json!({"properties": properties}))?;
    mappings.check_aliases()?;
    Ok(mappings)
}

#[rstest]
#[case::a_field(json!({"k": {"type": "keyword"}, "a": {"type": "alias", "path": "k"}}), "a", "k")]
#[case::a_multi_field(
    json!({"t": {"type": "text", "fields": {"raw": {"type": "keyword"}}}, "a": {"type": "alias", "path": "t.raw"}}),
    "a",
    "t.raw"
)]
#[case::in_an_object(json!({"k": {"type": "ip"}, "o": {"properties": {"a": {"type": "alias", "path": "k"}}}}), "o.a", "k")]
#[case::in_the_same_nested_object(
    json!({"o": {"type": "nested", "properties": {"k": {"type": "keyword"}, "p": {"properties": {"a": {"type": "alias", "path": "o.k"}}}}}}),
    "o.p.a",
    "o.k"
)]
fn an_alias_stands_for_a_field(
    #[case] properties: Value,
    #[case] alias: &str,
    #[case] target: &str,
) {
    let mappings = mapped(&properties).unwrap();
    assert!(mappings.has_aliases());
    assert_eq!(mappings.aliases(), [(alias.to_owned(), target)]);
    assert_eq!(mappings.target(alias), target);
    assert_eq!(mappings.target(target), target);
    assert_eq!(mappings.render()["properties"], properties);
}

#[test]
fn mappings_without_an_alias_have_none() {
    let mappings = mapped(&json!({"o": {"properties": {"k": {"type": "keyword"}}}})).unwrap();
    assert!(!mappings.has_aliases());
    assert!(mappings.aliases().is_empty());
    assert_eq!(mappings.target("nope"), "nope");
}

#[rstest]
#[case::no_path(json!({"a": {"type": "alias"}}), "The [path] property must be specified for field [a].")]
#[case::another_parameter(
    json!({"a": {"type": "alias", "path": "k", "foo": 1}}),
    "Mapping definition for [a] has unsupported parameters:  [foo : 1]"
)]
#[case::nothing(
    json!({"a": {"type": "alias", "path": "nope"}}),
    "Invalid [path] value [nope] for field alias [a]: an alias must refer to an existing field in the mappings."
)]
#[case::an_object(
    json!({"o": {"properties": {"k": {"type": "keyword"}}}, "a": {"type": "alias", "path": "o"}}),
    "Invalid [path] value [o] for field alias [a]: an alias must refer to an existing field in the mappings."
)]
#[case::itself(
    json!({"a": {"type": "alias", "path": "a"}}),
    "Invalid [path] value [a] for field alias [a]: an alias cannot refer to itself."
)]
#[case::another_alias(
    json!({"k": {"type": "keyword"}, "a": {"type": "alias", "path": "k"}, "b": {"type": "alias", "path": "a"}}),
    "Invalid [path] value [a] for field alias [b]: an alias cannot refer to another alias."
)]
#[case::in_a_multi_field(
    json!({"t": {"type": "text", "fields": {"a": {"type": "alias", "path": "t"}}}}),
    "Type [alias] cannot be used in multi field"
)]
fn an_alias_of_no_field_is_refused(#[case] properties: Value, #[case] reason: &str) {
    let error = mapped(&properties).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    assert_eq!(error.reason, reason);
}

#[rstest]
#[case::into_a_nested_object(
    json!({"o": {"type": "nested", "properties": {"k": {"type": "keyword"}}}, "a": {"type": "alias", "path": "o.k"}}),
    "The alias is not nested, but the target's nested scope is [o]."
)]
#[case::out_of_one(
    json!({"o": {"type": "nested", "properties": {"a": {"type": "alias", "path": "k"}}}, "k": {"type": "keyword"}}),
    "The alias's nested scope is [o], but the target is not nested."
)]
fn an_alias_stays_in_its_nested_object(#[case] properties: Value, #[case] reason: &str) {
    let error = mapped(&properties).unwrap_err();
    assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
    assert!(error.reason.ends_with(reason), "{}", error.reason);
}

fn update(field: &str, mapping: &Value) -> Result<Mappings, IndexError> {
    let mut mappings = mapped(&json!({
        "k": {"type": "keyword", "index": false},
        "n": {"type": "long"},
        "a": {"type": "alias", "path": "k"},
    }))?;
    mappings.merge(&MappingUpdate::parse(
        &json!({"properties": {field: mapping}}),
    )?)?;
    Ok(mappings)
}

#[rstest]
#[case::the_same("k")]
#[case::another("n")]
fn an_update_may_give_an_alias_a_target(#[case] target: &str) {
    let mappings = update("a", &json!({"type": "alias", "path": target})).unwrap();
    assert_eq!(
        mappings.properties["a"],
        FieldType::Alias(target.to_owned())
    );
}

#[rstest]
#[case::to_a_field(
    "a",
    json!({"type": "keyword"}),
    "Cannot merge a field alias mapping [a] with a mapping that is not for a field alias."
)]
#[case::from_a_field(
    "n",
    json!({"type": "alias", "path": "k"}),
    "mapper [n] cannot be changed from type [long] to [FieldAliasMapper]"
)]
#[case::to_an_object(
    "a",
    json!({"properties": {"x": {"type": "keyword"}}}),
    "can't merge a non object mapping [a] with an object mapping"
)]
fn an_update_does_not_make_an_alias_a_field(
    #[case] field: &str,
    #[case] mapping: Value,
    #[case] reason: &str,
) {
    assert_eq!(update(field, &mapping).unwrap_err().reason, reason);
}
