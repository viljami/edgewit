//! What the list of the compat test (`xy_fields.rs`) leaves open.

use rstest::rstest;
use serde_json::{Value, json};

use super::{read, shown};

const HEIGHT: &str =
    "Exception parsing coordinates: found Z value [3.0] but [ignore_z_value] parameter is [false]";

#[rstest]
#[case::list(json!([1, 2, 3]), HEIGHT)]
#[case::text(json!("1,2,3"), HEIGHT)]
#[case::wkt(json!("POINT(1 2 3)"), "Invalid WKT format, [POINT(1 2 3)]")]
#[case::geojson(json!({"type": "Point", "coordinates": [1, 2, 3]}), HEIGHT)]
fn a_height_is_refused_when_it_counts(#[case] value: Value, #[case] reason: &str) {
    assert_eq!(read(&value, false).unwrap_err().reason, reason);
    let place = read(&value, true).unwrap();
    assert_eq!(([place.x, place.y], place.z), ([1.0, 2.0], None));
}

#[rstest]
#[case::text_after_two(json!([1, 2, "x"]), "field type does not accept > 3 dimensions")]
#[case::height_as_text(json!([1, 2, "3"]), "field type does not accept > 3 dimensions")]
#[case::text(json!([1, "x"]), "For input string: \"x\"")]
#[case::one(json!([1]), "Current token (END_ARRAY) not numeric, cannot use numeric value accessors")]
#[case::flag(json!([1, true]), "Current token (VALUE_TRUE) not numeric, cannot use numeric value accessors")]
#[case::four(json!([1, 2, 3, 4]), "expecting xy_point as an array, a string, or an object format")]
#[case::points(json!("MULTIPOINT (1 2, 3 4)"), "[xy_point] supports only POINT among WKT primitives, but found [MULTIPOINT]")]
fn what_is_no_point_is_refused(#[case] value: Value, #[case] reason: &str) {
    assert_eq!(read(&value, true).unwrap_err().reason, reason);
}

#[rstest]
#[case::one(json!([1, "2.0"]), &["POINT (1.0 2.0)"])]
#[case::several(json!(["1,2", {"x": 3, "y": 4}]), &["POINT (1.0 2.0)", "POINT (3.0 4.0)"])]
#[case::one_is_none(json!(["1,2", "x"]), &[])]
#[case::none(json!([]), &[])]
fn points_are_shown_as_text(#[case] value: Value, #[case] texts: &[&str]) {
    assert_eq!(shown(&value, true), texts);
}
