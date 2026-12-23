//! Merging a `PUT /{index}/_mapping` body into an index's mappings.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    error::ErrorKind,
    mapping::{Dynamic, MappingUpdate, Mappings},
};

/// The AC13 index: a keyword, a date and an object with a long.
fn existing() -> Mappings {
    Mappings::parse(&json!({"dynamic": "strict", "properties": {
        "lvl": {"type": "keyword"},
        "ts": {"type": "date"},
        "price": {"type": "scaled_float", "scaling_factor": 100},
        "o": {"properties": {"x": {"type": "long"}}}
    }}))
    .unwrap()
}

fn merged(update: &Value) -> Result<Mappings, crate::error::IndexError> {
    let mut mappings = existing();
    mappings.merge(&MappingUpdate::parse(update).unwrap())?;
    Ok(mappings)
}

#[test]
fn adds_fields_at_any_depth() {
    let mappings = merged(&json!({"properties": {
        "host": {"type": "keyword"},
        "o": {"properties": {"y": {"type": "boolean"}}}
    }}))
    .unwrap();

    assert_eq!(
        mappings.render()["properties"],
        json!({
            "host": {"type": "keyword"},
            "lvl": {"type": "keyword"},
            "o": {"properties": {"x": {"type": "long"}, "y": {"type": "boolean"}}},
            "price": {"type": "scaled_float", "scaling_factor": 100.0},
            "ts": {"type": "date"}
        })
    );
}

#[rstest]
#[case::same_leaf(json!({"properties": {"lvl": {"type": "keyword"}}}))]
#[case::same_date_default_spelled_out(
    json!({"properties": {"ts": {"type": "date", "format": "strict_date_optional_time||epoch_millis"}}})
)]
#[case::same_factor(json!({"properties": {"price": {"type": "scaled_float", "scaling_factor": "100"}}}))]
#[case::same_object(json!({"properties": {"o": {"properties": {"x": {"type": "long"}}}}}))]
#[case::empty(json!({}))]
fn identical_fields_change_nothing(#[case] update: Value) {
    assert_eq!(merged(&update).unwrap(), existing());
}

#[rstest]
#[case::strict_to_false(json!({"dynamic": false}), Dynamic::False)]
#[case::absent_keeps_it(json!({"properties": {}}), Dynamic::Strict)]
fn dynamic_changes_only_when_given(#[case] update: Value, #[case] expected: Dynamic) {
    assert_eq!(merged(&update).unwrap().dynamic, expected);
}

/// An index created without `dynamic` shows it once a mapping update gives it, as OpenSearch does.
#[rstest]
#[case::given(json!({"dynamic": true}), json!({"dynamic": "true"}))]
#[case::absent(json!({"properties": {}}), json!({}))]
fn a_given_dynamic_is_shown_from_then_on(#[case] update: Value, #[case] shown: Value) {
    let mut mappings = Mappings::parse(&json!({})).unwrap();
    mappings
        .merge(&MappingUpdate::parse(&update).unwrap())
        .unwrap();
    assert_eq!(mappings.render(), shown);
}

#[rstest]
#[case::type_change(
    json!({"properties": {"lvl": {"type": "long"}}}),
    "mapper [lvl] cannot be changed from type [keyword] to [long]"
)]
#[case::nested_type_change(
    json!({"properties": {"o": {"properties": {"x": {"type": "short"}}}}}),
    "mapper [o.x] cannot be changed from type [long] to [short]"
)]
#[case::date_format_change(
    json!({"properties": {"ts": {"type": "date", "format": "epoch_millis"}}}),
    "Mapper for [ts] conflicts with existing mapper:\n\tCannot update parameter [format] from \
     [strict_date_optional_time||epoch_millis] to [epoch_millis]"
)]
#[case::factor_change(
    json!({"properties": {"price": {"type": "scaled_float", "scaling_factor": 10}}}),
    "Mapper for [price] conflicts with existing mapper:\n\tCannot update parameter [scaling_factor] from [100.0] \
     to [10.0]"
)]
#[case::object_to_leaf(
    json!({"properties": {"o": {"type": "keyword"}}}),
    "can't merge a non object mapping [o] with an object mapping"
)]
#[case::leaf_to_object(
    json!({"properties": {"lvl": {"properties": {"x": {"type": "long"}}}}}),
    "can't merge a non object mapping [lvl] with an object mapping"
)]
fn conflicts_are_illegal_arguments(#[case] update: Value, #[case] reason: &str) {
    let err = merged(&update).expect_err("conflict");
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(err.reason, reason);
}
