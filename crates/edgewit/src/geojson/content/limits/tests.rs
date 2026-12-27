use rstest::rstest;
use serde_json::{Value, json};

use super::Limits;

const LIMITS: Limits = Limits {
    points: 3,
    holes: 1,
    shapes: 2,
    depth: 1,
};

/// A line, or a ring, of so many points.
fn points(count: usize) -> Value {
    vec![json!([1, 2]); count].into()
}

fn shape(kind: &str, coordinates: &Value) -> Value {
    json!({"type": kind, "coordinates": coordinates})
}

fn collection(geometries: &Value) -> Value {
    json!({"type": "GeometryCollection", "geometries": geometries})
}

fn checked(geometry: &Value) -> Option<String> {
    let checked = LIMITS.check(geometry.as_object().unwrap());
    checked.err().map(|error| error.reason().to_owned())
}

#[rstest]
#[case::line(shape("LineString", &points(3)))]
#[case::polygon(shape("Polygon", &json!([points(3), points(3)])))]
#[case::lines(shape("MultiLineString", &json!([points(3), points(3)])))]
#[case::polygons(shape("MultiPolygon", &json!([[points(3)], [points(3), points(3)]])))]
#[case::collection(collection(&json!([collection(&json!([])), 5])))]
#[case::many_points(shape("MultiPoint", &points(9)))]
#[case::no_shape(json!({"coordinates": points(9)}))]
#[case::no_list(shape("LineString", &json!("x")))]
fn a_shape_within_the_limits_passes(#[case] geometry: Value) {
    assert_eq!(checked(&geometry), None);
}

#[rstest]
#[case::line(shape("LineString", &points(4)), "LineString has 4 coordinates, exceeds limit of 3")]
#[case::outer(shape("Polygon", &json!([points(4)])), "Polygon outer ring has 4 coordinates, exceeds limit of 3")]
#[case::hole(shape("Polygon", &json!([points(3), points(5)])), "Polygon hole 1 has 5 coordinates, exceeds limit of 3")]
#[case::holes(shape("Polygon", &json!([[], [], []])), "Polygon has 2 holes, exceeds limit of 1")]
#[case::lines(shape("MultiLineString", &json!([[], [], []])), "MultiLineString has 3 LineStrings, exceeds limit of 2")]
#[case::one_of_lines(shape("MultiLineString", &json!([[], points(4)])), "LineString has 4 coordinates, exceeds limit of 3")]
#[case::polygons(shape("MultiPolygon", &json!([[], [], []])), "MultiPolygon has 3 Polygons, exceeds limit of 2")]
#[case::one_of_polygons(shape("MultiPolygon", &json!([[points(4)]])), "Polygon outer ring has 4 coordinates, exceeds limit of 3")]
#[case::collection(collection(&json!([1, 2, 3])), "GeometryCollection has 3 geometries, exceeds limit of 2")]
#[case::inner(collection(&json!([shape("LineString", &points(4))])), "LineString has 4 coordinates, exceeds limit of 3")]
#[case::deep_point(
    collection(&json!([collection(&json!([shape("Point", &points(1))]))])),
    "GeometryCollection nesting depth 2 exceeds limit of 1"
)]
#[case::deep(
    collection(&json!([collection(&json!([collection(&json!([]))]))])),
    "GeometryCollection nesting depth 2 exceeds limit of 1"
)]
fn a_shape_over_a_limit_is_refused(#[case] geometry: Value, #[case] reason: &str) {
    assert_eq!(checked(&geometry).as_deref(), Some(reason));
}
