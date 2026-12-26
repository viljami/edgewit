//! Which documents a `geo_shape` field refuses. The compat tests (`geo_shape.rs`) have the errors as OpenSearch shows them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::IndexError,
    mapping::Mappings,
};

fn checked(document: &Value) -> Result<(), IndexError> {
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "s": {"type": "geo_shape"},
        "many": {"type": "geo_shape", "doc_values": false},
        "lax": {"type": "geo_shape", "ignore_malformed": true},
        "p": {"type": "xy_point"},
        "n": {"type": "nested", "properties": {"s": {"type": "geo_shape"}}},
    }}))
    .unwrap();
    check(&Rules::of(&meta), "1", document.as_object().unwrap())
}

#[rstest]
#[case::one(json!({"s": "POINT (1 2)"}))]
#[case::none(json!({"s": null}))]
#[case::one_and_another_field(json!({"s": "POINT (1 2)", "lax": "POINT (1 2)"}))]
#[case::two_without_doc_values(json!({"many": ["POINT (1 2)", "POINT (3 4)"]}))]
#[case::malformed(json!({"lax": "x y"}))]
#[case::one_in_each_object(json!({"n": [{"s": "POINT (1 2)"}, {"s": "POINT (3 4)"}], "s": "POINT (5 6)"}))]
fn a_shape_is_taken(#[case] document: Value) {
    checked(&document).unwrap();
}

const TWICE: &str = "appears more than once in this document (only one value is allowed per field)";

#[rstest]
#[case::two(json!({"s": ["POINT (1 2)", "POINT (3 4)"]}), "s")]
#[case::two_in_an_object(json!({"n": {"s": ["POINT (1 2)", "POINT (3 4)"]}}), "n.s")]
fn a_second_shape_is_refused(#[case] document: Value, #[case] field: &str) {
    let error = checked(&document).unwrap_err();
    assert_eq!(error.reason, format!("DocValuesField \"{field}\" {TWICE}"));
}

#[rstest]
#[case::text(json!("x y"), true)]
#[case::object(json!({"type": "x"}), true)]
#[case::number(json!(5), false)]
fn a_value_that_is_no_shape_is_refused(#[case] value: Value, #[case] has_cause: bool) {
    let error = checked(&json!({"s": value})).unwrap_err();
    assert_eq!(
        error.reason,
        "failed to parse field [s] of type [geo_shape]"
    );
    let detail = error.detail.unwrap();
    assert_eq!(detail.cause.is_none(), has_cause, "{detail:?}");
}

#[rstest]
#[case::no_point(json!(true), true, "expecting xy_point as an array, a string, or an object format")]
#[case::no_points(json!([]), false, "XYPoint cannot be empty")]
fn what_is_no_flat_point_is_refused(
    #[case] value: Value,
    #[case] is_root: bool,
    #[case] why: &str,
) {
    let error = checked(&json!({"p": value})).unwrap_err();
    assert_eq!(error.reason, "failed to parse field [p] of type [xy_point]");
    let detail = error.detail.unwrap();
    assert_eq!(detail.cause.is_some(), is_root);
    let cause = detail.caused_by.or(detail.cause).unwrap();
    assert_eq!(cause.reason, why);
}
