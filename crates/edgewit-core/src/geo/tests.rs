use rstest::rstest;
use serde_json::{Value, json};

use super::{Bounds, Point, Refusal, Shape, metres, parse, parse_wrapped};

#[rstest]
#[case::object(json!({"lat": 60.1699, "lon": 24.9384}), 60.1699, 24.9384)]
#[case::text(json!("60.4518,22.2666"), 60.4518, 22.2666)]
#[case::array(json!([18.0686, 59.3293]), 59.3293, 18.0686)]
#[case::wkt(json!("POINT (10.7522 59.9139)"), 59.9139, 10.7522)]
#[case::geojson(json!({"type": "point", "coordinates": [2.5, 1.5, 9]}), 1.5, 2.5)]
#[case::strings(json!({"lat": "1.5", "lon": "2.5"}), 1.5, 2.5)]
#[case::altitude(json!(" 1.5, 2.5 ,9"), 1.5, 2.5)]
#[case::lower_case_wkt(json!("point (2.5 1.5 9)"), 1.5, 2.5)]
#[case::pole(json!("POINT (180 -90)"), -90.0, 180.0)]
#[case::geohash(json!("u10"), 50.625, 0.0)]
#[case::geohash_in_object(json!({"geohash": "u10"}), 50.625, 0.0)]
fn a_point_reads_in_every_form(#[case] value: Value, #[case] lat: f64, #[case] lon: f64) {
    assert_eq!(parse(&value, "loc"), Ok(Point { lat, lon }));
}

#[rstest]
#[case::text(json!("u6sce"))]
#[case::object(json!({"geohash": "u6sce"}))]
fn a_geohash_reads_as_the_south_west_corner_of_its_cell(#[case] value: Value) {
    let corner = Point {
        lat: 59.326_171_875,
        lon: 18.061_523_437_5,
    };
    assert_eq!(parse(&value, "loc"), Ok(corner));
}

#[rstest]
#[case::bad_geohash(json!("nope"), Refusal::Malformed("unsupported symbol [o] in geohash [nope]".into()))]
#[case::upper_case(json!("U10"), Refusal::Malformed("unsupported symbol [U] in geohash [U10]".into()))]
#[case::no_letters(json!(""), Refusal::Malformed("empty geohash".into()))]
#[case::four_numbers(json!("1,2,3,4"), Refusal::Malformed("failed to parse [1,2,3,4], expected 2 or 3 coordinates but found: [4]".into()))]
#[case::text_latitude(json!("a,2"), Refusal::Malformed("latitude must be a number".into()))]
#[case::text_longitude(json!("1,b"), Refusal::Malformed("longitude must be a number".into()))]
#[case::endless(json!("1,inf"), Refusal::Malformed("longitude must be a number".into()))]
#[case::wkt_latitude(json!("POINT (1 91)"), Refusal::Malformed("Invalid WKT format".into()))]
#[case::wkt_longitude(json!("POINT (181 1)"), Refusal::Malformed("Invalid WKT format".into()))]
#[case::other_wkt(json!("MULTIPOINT (1 1)"), Refusal::Malformed("Invalid WKT format".into()))]
#[case::one_coordinate(json!({"type": "Point", "coordinates": [1]}), Refusal::Malformed("[geo_point] field type should have at least two dimensions".into()))]
#[case::empty(json!({}), Refusal::Malformed("token [END_OBJECT] not allowed".into()))]
#[case::no_longitude(json!({"lat": 1}), Refusal::Malformed("field [lon] missing".into()))]
#[case::no_latitude(json!({"lon": 1}), Refusal::Malformed("field [lat] missing".into()))]
#[case::null(json!({"lat": null, "lon": 1}), Refusal::Malformed("lat must be a number".into()))]
#[case::letters(json!({"lat": 1, "lon": "a"}), Refusal::Malformed("[lon] and [lat] must be valid double values".into()))]
#[case::too_much(json!({"lat": 1, "lon": 2, "x": 1}), Refusal::Malformed("field must be either [lon|lat], [type|coordinates], or [geohash]".into()))]
#[case::number(json!({"geohash": 5}), Refusal::Malformed("geohash must be a string".into()))]
#[case::no_coordinates(json!({"type": "Point"}), Refusal::Malformed("field [coordinates] missing".into()))]
#[case::no_type(json!({"coordinates": [1, 2]}), Refusal::Malformed("field [type] missing".into()))]
#[case::other_type(json!({"type": "Polygon", "coordinates": [1, 2]}), Refusal::Malformed("type must be Point".into()))]
#[case::text_coordinates(json!({"type": "Point", "coordinates": ["1", "2"]}), Refusal::Malformed("numeric value expected".into()))]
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
    let shape = Shape::Box(Bounds {
        top: 10.0,
        left: 170.0,
        bottom: -10.0,
        right: -170.0,
    });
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

#[rstest]
#[case::in_range(-90.0, -180.0, -90.0, -180.0)]
#[case::over_the_north_pole(100.0, 3.0, 80.0, -177.0)]
#[case::over_the_south_pole(-100.0, -3.0, -80.0, 177.0)]
#[case::round_to_itself(400.0, 10.0, 40.0, 10.0)]
#[case::past_the_antimeridian(10.0, 181.0, 10.0, -179.0)]
#[case::short_of_the_antimeridian(10.0, -181.0, 10.0, 179.0)]
#[case::half_a_circle_is_180(10.0, -540.0, 10.0, 180.0)]
#[case::both(95.0, 200.0, 85.0, 20.0)]
fn a_point_out_of_range_is_brought_into_it(
    #[case] lat: f64,
    #[case] lon: f64,
    #[case] in_lat: f64,
    #[case] in_lon: f64,
) {
    let point = parse_wrapped(&json!({"lat": lat, "lon": lon}));

    assert_eq!(
        point,
        Some(Point {
            lat: in_lat,
            lon: in_lon
        })
    );
}

#[rstest]
#[case::wkt_latitude(json!("POINT (0 90.5)"))]
#[case::wkt_longitude(json!("POINT (180.5 0)"))]
#[case::endless_latitude(json!("Infinity,1"))]
#[case::no_longitude(json!("1,NaN"))]
#[case::flag(json!(true))]
fn what_is_no_point_is_not_brought_into_range(#[case] value: Value) {
    assert_eq!(parse_wrapped(&value), None);
    assert!(matches!(parse(&value, "loc"), Err(Refusal::Malformed(_))));
}

#[test]
fn a_wkt_point_may_lie_on_the_edge() {
    let edge = Point {
        lat: -90.0,
        lon: 180.0,
    };
    assert_eq!(parse(&json!("POINT (180 -90)"), "loc"), Ok(edge));
}
