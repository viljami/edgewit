use rstest::rstest;
use serde_json::{Value, json};

use super::{Point, Refusal, Shape, metres, parse};

#[rstest]
#[case::object(json!({"lat": 60.1699, "lon": 24.9384}), 60.1699, 24.9384)]
#[case::text(json!("60.4518,22.2666"), 60.4518, 22.2666)]
#[case::array(json!([18.0686, 59.3293]), 59.3293, 18.0686)]
#[case::wkt(json!("POINT (10.7522 59.9139)"), 59.9139, 10.7522)]
#[case::strings(json!({"lat": "1.5", "lon": "2.5"}), 1.5, 2.5)]
fn a_point_reads_in_every_form(#[case] value: Value, #[case] lat: f64, #[case] lon: f64) {
    assert_eq!(parse(&value, "loc"), Ok(Point { lat, lon }));
}

#[test]
fn a_geohash_reads_as_its_cell_centre() {
    let point = parse(&json!("u6sce"), "loc").unwrap();
    assert!((point.lat - 59.33).abs() < 0.03, "{point:?}");
    assert!((point.lon - 18.07).abs() < 0.03, "{point:?}");
}

#[rstest]
#[case::bad_geohash(json!("nope"), Refusal::Malformed("unsupported symbol [o] in geohash [nope]".into()))]
#[case::latitude(json!({"lat": 95, "lon": 0}), Refusal::OutOfRange("illegal latitude value [95.0] for loc".into()))]
#[case::longitude(json!([181, 0]), Refusal::OutOfRange("illegal longitude value [181.0] for loc".into()))]
fn a_bad_point_is_refused(#[case] value: Value, #[case] refusal: Refusal) {
    assert_eq!(parse(&value, "loc"), Err(refusal));
}

#[test]
fn the_indexed_text_reads_back() {
    let point = Point {
        lat: 60.1699,
        lon: 24.9384,
    };
    assert_eq!(Point::from_indexed(&point.indexed()), Some(point));
}

#[test]
fn helsinki_to_turku_is_about_150_km() {
    let helsinki = Point {
        lat: 60.1699,
        lon: 24.9384,
    };
    let turku = Point {
        lat: 60.4518,
        lon: 22.2666,
    };
    let km = helsinki.distance(&turku) / 1000.0;
    assert!((149.0..152.0).contains(&km), "{km}");
}

#[test]
fn a_box_across_the_antimeridian_wraps() {
    let shape = Shape::Box {
        top: 10.0,
        left: 170.0,
        bottom: -10.0,
        right: -170.0,
    };
    assert!(shape.contains(&Point {
        lat: 0.0,
        lon: 179.0
    }));
    assert!(shape.contains(&Point {
        lat: 0.0,
        lon: -175.0
    }));
    assert!(!shape.contains(&Point { lat: 0.0, lon: 0.0 }));
}

#[rstest]
#[case::km("200km", 200_000.0)]
#[case::metres_word("15meters", 15.0)]
#[case::bare("12", 12.0)]
#[case::miles("1mi", 1609.344)]
#[case::nautical("2nmi", 3704.0)]
fn a_distance_reads_in_metres(#[case] text: &str, #[case] expected: f64) {
    assert_eq!(metres(text), Some(expected));
}
