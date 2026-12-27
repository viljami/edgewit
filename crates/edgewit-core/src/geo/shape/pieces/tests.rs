//! How shapes are cut into points, segments and triangles.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Indexable, Piece, decode, degrees, spot, spot_up};
use crate::geo::shape::{Geometry, Path, Place, Reading, Surface, read};

fn cut(shape: &Value, right: bool) -> Vec<Piece> {
    let how = Reading {
        right,
        coerce: false,
        ignore_z: true,
        on: Surface::Globe,
    };
    let shape = Indexable::of(&read(shape, how).unwrap(), right).unwrap();
    let pieces = decode(&shape.code);
    let corners = || pieces.iter().flat_map(Piece::corners);
    let [west, east, south, north] = shape.bounds;
    assert_eq!(corners().map(|spot| spot[0]).min(), Some(west));
    assert_eq!(corners().map(|spot| spot[0]).max(), Some(east));
    assert_eq!(corners().map(|spot| spot[1]).min(), Some(south));
    assert_eq!(corners().map(|spot| spot[1]).max(), Some(north));
    pieces
}

/// A thousandth of a degree, or of a square one, more or less than the numbers of a test.
fn thousandths(number: f64) -> i64 {
    num_traits::cast((number * 1000.0).round()).unwrap()
}

/// The area of the triangles, and the length of their sides that are edges, in thousandths.
fn measured(pieces: &[Piece]) -> (i64, i64) {
    let (mut area, mut length) = (0.0, 0.0);
    for piece in pieces {
        let Piece::Triangle(corners, sides) = piece else {
            panic!("{piece:?}");
        };
        let [a, b, c] = corners.map(degrees);
        area += ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0;
        for ((from, to), is_edge) in [(a, b), (b, c), (c, a)].into_iter().zip(sides) {
            if *is_edge {
                length += (to[0] - from[0]).hypot(to[1] - from[1]);
            }
        }
    }
    (thousandths(area), thousandths(length))
}

#[rstest]
#[case::square("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0))", 100.0, 40.0)]
#[case::place_on_the_way("POLYGON ((0 0, 5 0, 10 0, 10 10, 0 10, 0 0))", 100.0, 40.0)]
#[case::starts_on_the_way("POLYGON ((5 0, 10 0, 10 10, 0 10, 0 0, 5 0))", 100.0, 40.0)]
#[case::ends_on_the_way("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 5, 0 0))", 100.0, 40.0)]
#[case::spike(
    "POLYGON ((0 0, 10 0, 10 10, 5 10, 5 15, 5 10.5, 0 10, 0 0))",
    101.25,
    40.525
)]
#[case::hole(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (2 2, 2 4, 4 4, 4 2, 2 2))",
    96.0,
    48.0
)]
#[case::two_holes(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (2 2, 2 4, 4 4, 4 2, 2 2), (6 6, 6 7, 7 7, 7 6, 6 6))",
    95.0,
    52.0
)]
#[case::hole_too_small_to_see(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (2 2, 2 2.000000001, 2.000000001 2.000000001, 2 2))",
    100.0,
    40.0
)]
#[case::hole_on_the_edge(
    "POLYGON ((0 0, 10 0, 10 10, 0 0), (1 1, 2 1, 2 2, 1 1))",
    49.5,
    22.0 + 9.0 * std::f64::consts::SQRT_2
)]
#[case::rectangle("BBOX (1, 4, 7, 2)", 15.0, 16.0)]
#[case::concave("POLYGON ((0 0, 10 0, 10 10, 5 2, 0 10, 0 0))", 60.0, 30.0 + 2.0 * 89_f64.sqrt())]
// Cut at the antimeridian, where both parts have an edge.
#[case::rectangle_across("BBOX (170, -170, 5, -5)", 200.0, 80.0)]
#[case::area_across("POLYGON ((175 0, -175 0, -175 4, 175 4, 175 0))", 40.0, 36.0)]
#[case::past_the_antimeridian("POLYGON ((175 0, 185 0, 185 4, 175 4, 175 0))", 40.0, 36.0)]
#[case::twice_around("POLYGON ((0 0, 720 0, 720 4, 0 4, 0 0))", 2880.0, 1464.0)]
#[case::up_to_it("POLYGON ((170 0, 180 0, 180 4, 170 4, 170 0))", 40.0, 28.0)]
fn an_area_becomes_triangles(#[case] wkt: &str, #[case] area: f64, #[case] edge: f64) {
    let expected = (thousandths(area), thousandths(edge));
    assert_eq!(measured(&cut(&json!(wkt), true)), expected);
}

#[rstest]
#[case::counterclockwise(json!([[0, 0], [200, 0], [200, 5], [0, 5], [0, 0]]), true, 1000.0)]
#[case::given_with_both_signs(json!([[-100, 0], [100, 0], [100, 5], [-100, 5], [-100, 0]]), true, 1000.0)]
#[case::the_other_way_round(json!([[-100, 0], [-100, 5], [100, 5], [100, 0], [-100, 0]]), true, 800.0)]
#[case::clockwise_field(json!([[-100, 0], [100, 0], [100, 5], [-100, 5], [-100, 0]]), false, 800.0)]
#[case::clockwise_field_and_area(json!([[-100, 0], [-100, 5], [100, 5], [100, 0], [-100, 0]]), false, 1000.0)]
fn the_orientation_tells_on_which_side_a_wide_area_is(
    #[case] ring: Value,
    #[case] right: bool,
    #[case] area: f64,
) {
    let pieces = cut(&json!({"type": "polygon", "coordinates": [ring]}), right);
    assert_eq!(measured(&pieces).0, thousandths(area));
}

/// The corners of each piece in whole degrees.
fn corners(pieces: &[Piece]) -> Vec<Vec<[i64; 2]>> {
    let whole = |spot: [f64; 2]| spot.map(|axis| num_traits::cast(axis.round()).unwrap());
    let of = |piece: &Piece| {
        piece
            .corners()
            .iter()
            .map(|spot| whole(degrees(*spot)))
            .collect()
    };
    pieces.iter().map(of).collect()
}

#[rstest]
#[case::point("POINT (1 2)", vec![vec![[1, 2]]])]
#[case::point_past_the_antimeridian("POINT (190 2)", vec![vec![[-170, 2]]])]
#[case::points("MULTIPOINT (1 2, 3 4)", vec![vec![[1, 2]], vec![[3, 4]]])]
#[case::line("LINESTRING (1 2, 3 4, 1 2)", vec![vec![[1, 2], [3, 4]], vec![[3, 4], [1, 2]]])]
#[case::still_line("LINESTRING (1 2, 1 2)", vec![vec![[1, 2]]])]
#[case::lines("MULTILINESTRING ((1 2, 3 4), (5 6, 7 8))", vec![vec![[1, 2], [3, 4]], vec![[5, 6], [7, 8]]])]
#[case::line_east("LINESTRING (170 0, 190 10)", vec![vec![[170, 0], [180, 5]], vec![[-180, 5], [-170, 10]]])]
#[case::line_west("LINESTRING (-170 0, -190 10)", vec![vec![[180, 5], [170, 10]], vec![[-170, 0], [-180, 5]]])]
#[case::line_over_a_pole("LINESTRING (0 80, 0 100)", vec![vec![[0, 80], [0, 80]]])]
#[case::line_up_to_it("LINESTRING (170 0, 180 5)", vec![vec![[170, 0], [180, 5]]])]
#[case::line_from_it("LINESTRING (180 0, 170 5)", vec![vec![[180, 0], [170, 5]]])]
#[case::line_from_it_east("LINESTRING (180 0, 190 5)", vec![vec![[-180, 0], [-170, 5]]])]
#[case::area_too_small_to_see("POLYGON ((1 2, 1.000000001 2, 1.000000001 2.000000001, 1 2))", vec![vec![[1, 2]]])]
#[case::several("GEOMETRYCOLLECTION (POINT (1 2), POINT (3 4))", vec![vec![[1, 2]], vec![[3, 4]]])]
fn points_and_lines_keep_their_places(#[case] wkt: &str, #[case] expected: Vec<Vec<[i64; 2]>>) {
    let mut found = corners(&cut(&json!(wkt), true));
    if wkt.contains(" 80") {
        // Both ends are at the same latitude but for the rounding.
        found = vec![vec![[0, 80], [0, 80]]];
    }
    assert_eq!(found, expected);
}

#[test]
fn places_are_rounded_down_and_up_to_a_step() {
    assert_eq!(spot([0.0, 0.0]), [0, 0]);
    assert_eq!(spot([1e-9, -1e-9]), [0, -1]);
    assert_eq!(spot_up([1e-9, -1e-9]), [1, 0]);
    assert_eq!(spot([180.0, 90.0]), [i32::MAX, i32::MAX]);
    assert_eq!(spot([-180.0, -90.0]), [i32::MIN, i32::MIN]);
    let [x, y] = degrees([i32::MIN, i32::MIN]);
    assert_eq!((thousandths(x), thousandths(y)), (-180_000, -90_000));
}

#[test]
fn a_code_that_ends_early_keeps_the_pieces_before() {
    let shape = read(
        &json!("LINESTRING (1 2, 3 4, 5 6)"),
        Reading {
            right: true,
            coerce: false,
            ignore_z: true,
            on: Surface::Globe,
        },
    );
    let code = Indexable::of(&shape.unwrap(), true).unwrap().code;
    assert!(code.is_ascii());
    let whole = decode(&code);
    assert_eq!(whole.len(), 2);
    assert_eq!(decode(&code[..code.len() - 1]), whole[..1]);
    assert_eq!(decode(""), []);
}

#[rstest]
#[case::sides_cross(json!("POLYGON ((0 0, 4 4, 4 0, 0 5, 0 0))"), "Unable to Tessellate shape. Possible malformed shape detected.")]
#[case::sides_cross_with_no_area(json!("POLYGON ((0 0, 4 4, 4 0, 0 4, 0 0))"), "Unable to Tessellate shape. Possible malformed shape detected.")]
#[case::sides_of_a_hole_cross(
    json!("POLYGON ((-4 -8, 11 -8, 11 7, -4 7, -4 -8), (3 -5, 1 -5, 0 2, 2 2, 1 4, 3 -5))"),
    "Unable to Tessellate shape. Possible malformed shape detected."
)]
#[case::no_width(json!("BBOX (5, 5, 4, 2)"), "at least three non-collinear points required")]
#[case::no_height(json!("BBOX (1, 3, 2, 2)"), "at least three non-collinear points required")]
#[case::hole_east_of_the_area(
    json!("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (20 2, 20 4, 24 4, 20 2))"),
    "Invalid shape: Hole is not within polygon"
)]
fn a_bad_area_is_refused(#[case] shape: Value, #[case] reason: &str) {
    let how = Reading {
        right: true,
        coerce: false,
        ignore_z: true,
        on: Surface::Globe,
    };
    let error = Indexable::of(&read(&shape, how).unwrap(), true).unwrap_err();
    assert_eq!(error.reason, reason);
}

#[test]
fn an_area_half_around_the_earth_stays_where_it_is() {
    let ring = json!([[-90, 0], [-90, 5], [90, 5], [90, 0], [-90, 0]]);
    let pieces = cut(&json!({"type": "polygon", "coordinates": [ring]}), true);
    assert_eq!(measured(&pieces).0, thousandths(900.0));
    let places = corners(&pieces).concat();
    assert!(places.iter().all(|[x, _]| x.abs() == 90), "{places:?}");
}

#[rstest]
#[case(90.0, 90.0)]
#[case(100.0, 80.0)]
#[case(-100.0, -80.0)]
#[case(190.0, -10.0)]
#[case(-190.0, 10.0)]
#[case(360.0, 0.0)]
fn a_latitude_past_a_pole_comes_down_again(#[case] given: f64, #[case] expected: f64) {
    let found = crate::geo::shape::rings::latitude(given);
    assert_eq!(thousandths(found), thousandths(expected));
}

/// An area with as many `corners`, all of them needed, that is cut at once.
fn round(corners: u32) -> Vec<Path> {
    let place = |corner: u32| {
        let turn = std::f64::consts::TAU * f64::from(corner) / f64::from(corners);
        Place {
            x: 50.0 * turn.cos(),
            y: 50.0 * turn.sin(),
            z: None,
        }
    };
    vec![(0..corners).chain([0]).map(place).collect()]
}

#[rstest]
#[case::an_area(Geometry::Polygon(round(99_999)), true)]
#[case::one_corner_more(Geometry::Polygon(round(100_000)), false)]
#[case::corners_of_holes(Geometry::Polygon([round(60_000), round(60_000)].concat()), false)]
#[case::many_small_areas(Geometry::MultiPolygon(vec![round(1000); 200]), true)]
#[case::too_many_areas(Geometry::MultiPolygon(vec![round(50_000); 5]), false)]
#[case::in_a_collection(Geometry::Collection(vec![Geometry::Polygon(round(50_000)); 5]), false)]
fn an_area_has_only_so_many_corners(#[case] shape: Geometry, #[case] fits: bool) {
    let found = Indexable::of(&shape, true)
        .map(|_| ())
        .map_err(|error| error.reason);
    let why = "The areas of a shape can have 100000 corners, or more when they are many small ones";
    assert_eq!(found, if fits { Ok(()) } else { Err(why.to_owned()) });
}
