//! What OpenSearch 3.10.1 takes for derived fields and shows of them, recorded from it.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{self, Rules},
    mapping::{MappingUpdate, Mappings},
};

const SHOWN: &str = "emit(1)";

/// A derived field `a` of the type `long` with `more`.
fn with(more: &Value) -> Value {
    let mut field = json!({"type": "long", "script": SHOWN});
    for (name, value) in more.as_object().unwrap() {
        field[name] = value.clone();
    }
    json!({"a": field})
}

#[rstest]
#[case::nothing(json!({}), Value::Null)]
#[case::an_empty_list(json!([]), Value::Null)]
#[case::an_empty_list_for_a_field(json!({"a": []}), Value::Null)]
#[case::no_script(json!({"a": {"type": "long"}}), json!({"a": {"type": "long"}}))]
#[case::a_bad_script(
    json!({"a": {"type": "long", "script": "emit("}}),
    json!({"a": {"type": "long", "script": {"source": "emit(", "lang": "painless"}}})
)]
#[case::a_stored_script(
    json!({"a": {"type": "long", "script": {"id": "nope"}}}),
    json!({"a": {"type": "long", "script": {"id": "nope"}}})
)]
#[case::copies(
    with(&json!({"copy_to": "x", "meta": {"a": "b"}, "fields": {}})),
    json!({"a": {"type": "long", "script": {"source": SHOWN, "lang": "painless"}, "copy_to": ["x"]}})
)]
#[case::numbers_as_texts(
    with(&json!({"format": 1, "prefilter_field": 3, "ignore_malformed": false})),
    json!({"a": {
        "type": "long", "script": {"source": SHOWN, "lang": "painless"},
        "format": "1", "prefilter_field": "3", "ignore_malformed": false,
    }})
)]
#[case::the_default_format(
    with(&json!({"format": "strict_date_optional_time||epoch_millis"})),
    json!({"a": {"type": "long", "script": {"source": SHOWN, "lang": "painless"}}})
)]
#[case::types_inside(
    json!({"a": {"type": "object", "properties": {"b": "long", "a.c": "date"}}}),
    json!({"a": {"type": "object", "properties": {"b": "long", "a.c": "date"}}})
)]
fn a_derived_field_is_shown(#[case] given: Value, #[case] shown: Value) {
    let mappings = Mappings::parse(&json!({"derived": given})).unwrap();

    assert_eq!(mappings.render()["derived"], shown);
}

#[rstest]
#[case::a_list(json!([1]), "derived must be a map type")]
#[case::a_text(json!("a"), "derived must be a map type")]
#[case::null(json!(null), "derived must be a map type")]
#[case::a_number(
    json!({"a": 1}),
    "Expected map for property [derived_fields] on field [a] but got a class java.lang.String"
)]
#[case::no_type(json!({"a": {"script": SHOWN}}), "Type [] isn't supported in Derived field context.")]
#[case::another_type(
    json!({"a": {"type": "integer"}}),
    "Type [integer] isn't supported in Derived field context."
)]
#[case::a_type_that_is_a_number(
    json!({"a": {"type": 1}}),
    "class java.lang.Integer cannot be cast to class java.lang.String (java.lang.Integer and java.lang.String are in module java.base of loader 'bootstrap')"
)]
#[case::no_type_at_all(
    json!({"a": {"type": null}}),
    "[type] on mapper [a] of type [null] must not have a [null] value"
)]
#[case::an_unknown_parameter(
    with(&json!({"zz": 1})),
    "unknown parameter [zz] on mapper [a] of type [long]"
)]
#[case::a_script_of_null(
    with(&json!({"script": null})),
    "[script] on mapper [a] of type [long] must not have a [null] value"
)]
#[case::a_script_that_is_a_number(
    with(&json!({"script": 1})),
    "Script value should be a String or a Map"
)]
#[case::a_script_of_nothing(
    with(&json!({"script": {}})),
    "Expected one of [source] or [id] fields, but found none"
)]
#[case::a_type_of_null_inside(
    with(&json!({"properties": {"b": null}})),
    "[properties] values can't be null (field [a])"
)]
#[case::a_number_inside(
    with(&json!({"properties": {"b": 1}})),
    "[properties] values can only be strings, but got Integer[1] for field [a]"
)]
#[case::a_list_inside(
    with(&json!({"properties": ["a"]})),
    "[properties] must be an object, got ArrayList[[a]] for field [a]"
)]
#[case::no_name(json!({"": {"type": "long"}}), "name cannot be empty string")]
#[case::a_dot(json!({".": {"type": "long"}}), "Invalid field name .")]
#[case::a_name_with_a_dot(
    json!({"a.b": {"type": "long"}}),
    "the derived field [a.b] is not supported by Edgewit: give an [object] with [properties] for a name with a dot"
)]
#[case::a_metadata_field(json!({"_id": {"type": "long"}}), "Field [_id] is defined more than once")]
fn what_no_derived_field_can_be_is_refused(#[case] given: Value, #[case] reason: &str) {
    let refused = Mappings::parse(&json!({"derived": given})).unwrap_err();

    assert_eq!(refused.reason, reason);
}

#[test]
fn a_mapped_field_has_no_type_derived() {
    let given = json!({"properties": {"a": {"type": "derived", "script": SHOWN}}});

    let refused = Mappings::parse(&given).unwrap_err();

    let reason = "Type [derived] isn't supported in Derived field context.";
    assert_eq!(refused.reason, reason);
}

#[rstest]
#[case::the_same_name(
    json!({"derived": {"a": {"type": "long"}}, "properties": {"a": {"type": "keyword"}}}),
    "mapper [a] cannot be changed from type [derived] to [keyword]"
)]
#[case::a_field_for_a_derived_one(
    json!({"properties": {"d": {"type": "long"}}}),
    "mapper [d] cannot be changed from type [derived] to [long]"
)]
#[case::a_derived_field_for_another(
    json!({"derived": {"n": {"type": "long"}}}),
    "mapper [n] cannot be changed from type [integer] to [derived]"
)]
fn a_name_is_that_of_one_field(#[case] update: Value, #[case] reason: &str) {
    let given =
        json!({"derived": {"d": {"type": "long"}}, "properties": {"n": {"type": "integer"}}});
    let mut mappings = Mappings::parse(&given).unwrap();

    let refused = MappingUpdate::parse(&update).and_then(|update| mappings.merge(&update));

    assert_eq!(refused.unwrap_err().reason, reason);
}

#[test]
fn an_update_replaces_a_derived_field() {
    let mut mappings = Mappings::parse(&json!({"derived": with(&json!({}))})).unwrap();
    let update = json!({"derived": {"a": {"type": "keyword"}, "b": {"type": "date"}}});

    let update = MappingUpdate::parse(&update).unwrap();
    mappings.merge(&update).unwrap();

    let shown = json!({"a": {"type": "keyword"}, "b": {"type": "date"}});
    assert_eq!(mappings.render()["derived"], shown);
}

/// The error for a document with `source` in an index with the derived field `a`, which gets the copies of `c`.
fn refused(dynamic: &str, source: &Value) -> Option<(String, Option<String>)> {
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({
        "dynamic": dynamic,
        "derived": {"a": {"type": "long"}},
        "properties": {"c": {"type": "keyword", "copy_to": "a"}},
    }))
    .unwrap();
    let source = source.as_object().unwrap();
    assert_eq!(meta.mappings.dynamic_fields(source).unwrap(), None);
    let error = document::check(&Rules::of(&meta), "1", source).err()?;
    let cause = error.detail.and_then(|detail| detail.caused_by);
    Some((error.reason, cause.map(|cause| cause.reason)))
}

#[rstest]
#[case::a_text(json!({"a": "zz"}), "zz")]
#[case::null(json!({"a": null}), "null")]
#[case::the_first_of_a_list(json!({"a": [[], 1, 2]}), "1")]
#[case::an_object(json!({"a": {"b": 1}}), "{b=1}")]
#[case::a_copy(json!({"c": "x"}), "x")]
fn no_document_gives_a_value(
    #[values("true", "strict", "false")] dynamic: &str,
    #[case] source: Value,
    #[case] shown: &str,
) {
    let reason = format!(
        "failed to parse field [a] of type [derived] in document with id '1'. Preview of field's value: '{shown}'"
    );

    let cause = Some("should not be invoked".to_owned());
    assert_eq!(refused(dynamic, &source), Some((reason, cause)));
}

#[test]
fn nothing_is_below_a_derived_field() {
    let reason = "Could not dynamically add mapping for field [a.b]. Existing mapping for [a] must be of type object but found [derived].";

    let found = refused("true", &json!({"a.b": 1}));

    assert_eq!(found, Some((reason.to_owned(), None)));
    assert_eq!(refused("true", &json!({"a": [[]]})), None);
}
