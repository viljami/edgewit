//! What Edgewit alone refuses in a `geo_shape` field, and how an update is taken over. The compat tests
//! (`geo_shape.rs`) have the rest.

use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn field(params: &Value) -> Value {
    let mut definition = json!({"type": "geo_shape"});
    let params = params.as_object().unwrap().clone();
    definition.as_object_mut().unwrap().extend(params);
    json!({"properties": {"s": definition}})
}

#[rstest]
#[case::strategy("strategy", json!("recursive"))]
#[case::tree("tree", json!("quadtree"))]
#[case::precision("precision", json!("100m"))]
#[case::tree_levels("tree_levels", json!(5))]
#[case::distance_error("distance_error_pct", json!(0.1))]
#[case::points_only("points_only", json!(true))]
fn parameters_of_a_grid_are_refused(#[case] param: &str, #[case] value: Value) {
    let error = Mappings::parse(&field(&json!({param: value}))).unwrap_err();
    let expected =
        format!("parameter [{param}] of type [geo_shape] on field [s] is not supported by Edgewit");
    assert_eq!(error.reason, expected);
}

#[rstest]
#[case::orientation(json!({"orientation": "x"}), "Unknown orientation [x]")]
#[case::coerce(json!({"coerce": "x"}), "Could not convert [s.coerce] to boolean")]
#[case::height(json!({"ignore_z_value": 1}), "Could not convert [s.ignore_z_value] to boolean")]
#[case::malformed(json!({"ignore_malformed": "x"}), "Could not convert [s.ignore_malformed] to boolean")]
#[case::index(json!({"index": "x"}), "Could not convert [s.index] to boolean")]
fn bad_values_are_refused(#[case] params: Value, #[case] reason: &str) {
    let error = Mappings::parse(&field(&params)).unwrap_err();
    assert_eq!(error.reason, reason);
}

#[test]
fn an_unknown_parameter_is_refused() {
    let error = Mappings::parse(&field(&json!({"foo": 1}))).unwrap_err();
    assert!(error.reason.contains("[foo : 1]"), "{}", error.reason);
}

#[rstest]
#[case::right("counterclockwise", "RIGHT")]
#[case::right_short("ccw", "RIGHT")]
#[case::right_letters("Right", "RIGHT")]
#[case::left("clockwise", "LEFT")]
#[case::left_short("CW", "LEFT")]
#[case::left_word("left", "LEFT")]
fn orientations_have_three_names_each(#[case] given: &str, #[case] shown: &str) {
    let mappings = Mappings::parse(&field(&json!({"orientation": given}))).unwrap();
    assert_eq!(mappings.render(), field(&json!({"orientation": shown})));
}

#[test]
fn an_update_changes_what_it_names() {
    let mut mappings =
        Mappings::parse(&field(&json!({"coerce": true, "orientation": "left"}))).unwrap();
    let mut update = |params: Value| {
        let update = MappingUpdate::parse(&field(&params)).unwrap();
        mappings.merge(&update).unwrap();
        mappings.render()
    };
    let expected = json!({"coerce": true, "orientation": "LEFT", "ignore_z_value": false});
    assert_eq!(update(json!({"ignore_z_value": false})), field(&expected));
    let expected = json!({"coerce": false, "orientation": "RIGHT", "ignore_z_value": false});
    assert_eq!(
        update(json!({"coerce": false, "orientation": "right"})),
        field(&expected)
    );
}

#[test]
fn defaults_are_not_shown() {
    let given =
        json!({"doc_values": true, "store": false, "index": false, "ignore_malformed": false});
    let mappings = Mappings::parse(&field(&given)).unwrap();
    assert_eq!(
        mappings.render(),
        field(&json!({"ignore_malformed": false}))
    );
    let given = json!({"doc_values": false, "store": true});
    assert_eq!(
        Mappings::parse(&field(&given)).unwrap().render(),
        field(&given)
    );
}

#[rstest]
#[case::doc_values(json!({"doc_values": false}), "mapper [s] has different [doc_values] values")]
#[case::store(json!({"store": true}), "mapper [s] has different [store] values")]
#[case::both(
    json!({"doc_values": false, "store": true}),
    "mapper [s] has different [doc_values] values, mapper [s] has different [store] values"
)]
fn an_update_cannot_change_what_is_kept(#[case] params: Value, #[case] conflicts: &str) {
    let mut mappings = Mappings::parse(&field(&json!({}))).unwrap();
    let update = MappingUpdate::parse(&field(&params)).unwrap();
    let error = mappings.merge(&update).unwrap_err();
    let expected = format!("Mapper for [s] conflicts with existing mapping:\n[{conflicts}]");
    assert_eq!(error.reason, expected);
}
