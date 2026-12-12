//! `text` fields: merging with the `PUT /{index}/_mapping` rules, and how GET shows them.

use serde_json::json;

use crate::mapping::{FieldType, MappingUpdate, Mappings};

fn mappings(value: &serde_json::Value) -> Mappings {
    Mappings::parse(value).expect("valid mappings")
}

fn merged(existing: &serde_json::Value, update: &serde_json::Value) -> Result<Mappings, String> {
    let mut mappings = mappings(existing);
    let update = MappingUpdate::parse(update).expect("valid update");
    mappings
        .merge(&update)
        .map(|()| mappings)
        .map_err(|err| err.reason)
}

#[test]
fn analyzer_cannot_change_even_to_the_default_by_name() {
    let err = merged(
        &json!({"properties": {"a": {"type": "text"}}}),
        &json!({"properties": {"a": {"type": "text", "analyzer": "standard"}}}),
    )
    .expect_err("a changed analyzer conflicts");

    assert_eq!(
        err,
        "Mapper for [a] conflicts with existing mapper:\n\tCannot update parameter [analyzer] from [default] to [standard]"
    );
}

#[test]
fn search_analyzer_is_replaced_and_multi_fields_are_added() {
    let merged = merged(
        &json!({"properties": {"a": {"type": "text", "search_analyzer": "simple", "fields": {"raw": {"type": "keyword"}}}}}),
        &json!({"properties": {"a": {"type": "text", "fields": {"n": {"type": "long"}}}}}),
    )
    .expect("compatible update");

    let FieldType::Text(text) = &merged.properties["a"] else {
        panic!("a is not text: {merged:?}");
    };
    assert_eq!(text.search_analyzer, None);
    assert_eq!(
        text.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["n", "raw"]
    );
}

#[test]
fn a_multi_field_cannot_change_type() {
    let err = merged(
        &json!({"properties": {"d": {"type": "text", "fields": {"raw": {"type": "keyword"}}}}}),
        &json!({"properties": {"d": {"type": "text", "fields": {"raw": {"type": "long"}}}}}),
    )
    .expect_err("a changed multi-field type conflicts");

    assert_eq!(
        err,
        "mapper [d.raw] cannot be changed from type [keyword] to [long]"
    );
}

#[test]
fn text_renders_its_parameters() {
    let mappings = mappings(&json!({"properties": {
        "a": {"type": "text"},
        "b": {"type": "text", "analyzer": "standard", "search_analyzer": "whitespace", "fields": {"raw": {"type": "keyword"}}}
    }}));

    assert_eq!(
        mappings.render()["properties"],
        json!({
            "a": {"type": "text"},
            "b": {"type": "text", "analyzer": "standard", "search_analyzer": "whitespace", "fields": {"raw": {"type": "keyword"}}}
        })
    );
}
