//! `text` fields: merging with the `PUT /{index}/_mapping` rules, and how GET shows them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    create_body::CreateBody,
    mapping::{FieldType, MappingUpdate, Mappings},
};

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

/// `tests/shown.json` has the analyzers of an index besides `sy`, a field, and what OpenSearch 3.10.1 shows of it, or `! `
/// and why it refuses the index.
#[test]
fn fields_are_shown_and_refused_as_in_opensearch() {
    let cases: Vec<(Value, Value, Value)> =
        serde_json::from_str(include_str!("tests/shown.json")).unwrap();
    for (mut analyzers, field, expected) in cases {
        analyzers["sy"] = json!({"tokenizer": "whitespace"});
        let body = json!({
            "settings": {"analysis": {"analyzer": analyzers}},
            "mappings": {"properties": {"t": field}},
        });

        let shown = match CreateBody::parse(body.to_string().as_bytes()) {
            Ok(created) => created.mappings.render()["properties"]["t"].clone(),
            Err(error) => json!(format!("! {}", error.reason)),
        };

        assert_eq!(shown, expected, "{body}");
    }
}

#[rstest]
#[case::set(json!({"position_increment_gap": 0}), "-1", "0")]
#[case::unset(json!({}), "-1", "")]
fn the_gap_cannot_change(#[case] params: Value, #[case] from: &str, #[case] to: &str) {
    let mut field = json!({"type": "text"});
    field
        .as_object_mut()
        .unwrap()
        .extend(params.as_object().unwrap().clone());

    let result = merged(
        &json!({"properties": {"a": {"type": "text"}}}),
        &json!({"properties": {"a": field}}),
    );

    if to.is_empty() {
        assert!(result.is_ok());
    } else {
        assert_eq!(
            result.unwrap_err(),
            format!(
                "Mapper for [a] conflicts with existing mapper:\n\tCannot update parameter [position_increment_gap] from [{from}] to [{to}]"
            )
        );
    }
}

/// OpenSearch takes a gap below 0 and then refuses each document with two values.
#[test]
fn a_gap_below_0_is_refused() {
    let field = json!({"properties": {"o": {"properties": {"t": {"type": "text", "position_increment_gap": -2}}}}});

    let error = Mappings::parse(&field).unwrap_err();

    assert_eq!(
        error.reason,
        "[position_increment_gap] on field [o.t] must be 0 or more in Edgewit, got [-2]"
    );
}
