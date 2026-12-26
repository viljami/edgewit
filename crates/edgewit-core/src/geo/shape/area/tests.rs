//! How the shape of a query lies to that of a document.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Area, Edges, Flat, Spot, is_apart, meet, nearest};
use crate::geo::shape::{
    Reading, Surface,
    pieces::{Indexable, Piece, decode},
    query::{Relation, parts, ring_of},
    read, read_query,
};

fn indexed(shape: &Value) -> Vec<Piece> {
    let how = Reading {
        right: true,
        coerce: false,
        ignore_z: true,
        on: Surface::Globe,
    };
    decode(
        &Indexable::of(&read(shape, how).unwrap(), true)
            .unwrap()
            .code,
    )
}

fn asked(shape: &Value) -> Vec<Area> {
    parts(&read_query(shape).unwrap().unwrap()).unwrap()
}

/// The relations but `disjoint` in which the shape of a document is to that of a query, by their first letters.
fn relations(document: &Value, query: &Value) -> String {
    let (pieces, parts) = (indexed(document), asked(query));
    let holds = |relation: Relation| relation.holds(&parts, &pieces, Surface::Globe);
    assert_ne!(holds(Relation::Disjoint), holds(Relation::Intersects));
    [
        (Relation::Intersects, 'i'),
        (Relation::Within, 'w'),
        (Relation::Contains, 'c'),
    ]
    .into_iter()
    .filter(|(relation, _)| holds(*relation))
    .map(|(_, letter)| letter)
    .collect()
}

const SQUARE: &str = "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0))";
const RING: &str = "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (3 3, 3 7, 7 7, 7 3, 3 3))";
/// Like a U.
const COURT: &str = "POLYGON ((0 0, 10 0, 10 10, 8 10, 8 2, 2 2, 2 10, 0 10, 0 0))";

#[rstest]
#[case::the_same_point("POINT (1 2)", "POINT (1 2)", "iwc")]
#[case::other_longitude("POINT (1 2)", "POINT (1.1 2)", "")]
#[case::other_latitude("POINT (1 2)", "POINT (1 2.1)", "")]
#[case::point_on_a_line("LINESTRING (0 0, 4 0)", "POINT (2 0)", "ic")]
#[case::point_beside_a_line("LINESTRING (0 0, 4 4)", "POINT (2 3)", "")]
#[case::point_past_a_line("LINESTRING (0 0, 4 0)", "POINT (5 0)", "")]
#[case::point_in_an_area(SQUARE, "POINT (2.5 3)", "ic")]
#[case::point_beside_an_area(SQUARE, "POINT (12 3)", "")]
#[case::point_in_a_hole(RING, "POINT (5 4.5)", "")]
#[case::point_beside_a_hole(RING, "POINT (2 5)", "ic")]
#[case::one_of_two_points(SQUARE, "MULTIPOINT (2 3, 12 3)", "i")]
#[case::two_points(SQUARE, "MULTIPOINT (2 3, 4 3)", "ic")]
fn a_point_is_asked_for(#[case] document: &str, #[case] query: &str, #[case] expected: &str) {
    assert_eq!(relations(&json!(document), &json!(query)), expected);
}

#[rstest]
#[case::point_on_it("POINT (2 2)", "LINESTRING (0 0, 4 4)", "iw")]
#[case::point_beside_it("POINT (2 3)", "LINESTRING (0 0, 4 4)", "")]
#[case::crossing("LINESTRING (0 4, 4 0)", "LINESTRING (0 0, 4 4.5)", "i")]
#[case::not_crossing("LINESTRING (0 4, 1 2)", "LINESTRING (0 0, 4 4.5)", "")]
#[case::through_an_area(SQUARE, "LINESTRING (-3 4, 14 5)", "i")]
#[case::ends_in_an_area(SQUARE, "LINESTRING (-3 4, 4 5)", "i")]
#[case::in_an_area(SQUARE, "LINESTRING (3 4, 4 5.5, 1 9)", "ic")]
#[case::beside_an_area(SQUARE, "LINESTRING (13 4, 14 5)", "")]
#[case::in_a_hole(RING, "LINESTRING (4 4, 6 5)", "")]
#[case::over_a_hole(RING, "LINESTRING (1 4, 9 5)", "i")]
#[case::around_a_hole(RING, "LINESTRING (1 1.5, 9 2, 9 8, 1 9)", "ic")]
#[case::between_the_arms(COURT, "LINESTRING (5 3, 5 9)", "")]
#[case::over_the_arms(COURT, "LINESTRING (1 5, 9 5.5)", "i")]
fn a_line_is_asked_for(#[case] document: &str, #[case] query: &str, #[case] expected: &str) {
    let (document, query) = (json!(document), json!(query));
    let (pieces, parts) = (indexed(&document), asked(&query));
    let letters = [
        (Relation::Intersects, 'i'),
        (Relation::Within, 'w'),
        (Relation::Contains, 'c'),
    ];
    let holds = letters
        .into_iter()
        .filter(|(relation, _)| relation.holds(&parts, &pieces, Surface::Globe));
    assert_eq!(
        holds.map(|(_, letter)| letter).collect::<String>(),
        expected
    );
}

#[rstest]
#[case::point_in_it("POINT (2 3)", SQUARE, "iw")]
#[case::point_beside_it("POINT (12 3)", SQUARE, "")]
#[case::point_in_the_hole("POINT (5 5)", RING, "")]
#[case::line_in_it("LINESTRING (2 3, 8 9)", SQUARE, "iw")]
#[case::line_out_of_it("LINESTRING (2 3, 8 19)", SQUARE, "i")]
#[case::line_through_it("LINESTRING (-2 3, 18 4)", SQUARE, "i")]
#[case::line_beside_it("LINESTRING (12 3, 18 9)", SQUARE, "")]
#[case::line_over_the_hole("LINESTRING (1 4, 9 5)", RING, "i")]
#[case::line_in_the_hole("LINESTRING (4 4, 6 5)", RING, "")]
#[case::line_out_of_the_hole("LINESTRING (4 4, 9 5)", RING, "i")]
#[case::line_over_the_arms("LINESTRING (1 5, 9 5.5)", COURT, "i")]
#[case::line_between_the_arms("LINESTRING (5 3, 5.5 9)", COURT, "")]
#[case::area_in_it("POLYGON ((1 1, 3 1.5, 2 4, 1 1))", SQUARE, "iw")]
#[case::area_around_it("POLYGON ((-9 -8, 29 -7, 28 29, -7 28, -9 -8))", SQUARE, "ic")]
#[case::area_over_its_edge("POLYGON ((1 1, 13 1.5, 2 4, 1 1))", SQUARE, "i")]
#[case::area_beside_it("POLYGON ((21 1, 23 1.5, 22 4, 21 1))", SQUARE, "")]
#[case::area_in_the_hole("POLYGON ((4 4, 6 4.5, 5 6, 4 4))", RING, "")]
#[case::area_around_the_hole("POLYGON ((1 1, 9 2, 8 9, 2 8, 1 1))", RING, "i")]
#[case::hole_around_it(
    "POLYGON ((-9 -9, 29 -8, 28 29, -8 28, -9 -9), (-2 -3, -3 12, 12 13, 13 -2, -2 -3))",
    SQUARE,
    ""
)]
#[case::hole_in_the_document(RING, "POLYGON ((-2 -3, 13 -2, 12 13, -3 12, -2 -3))", "iw")]
#[case::hole_over_a_hole(
    RING,
    "POLYGON ((1 1, 9 1.5, 8.5 9, 1.5 8.5, 1 1), (4 4, 4 6, 6 6, 6 4, 4 4))",
    "i"
)]
#[case::arms_around_it(COURT, "POLYGON ((3 3, 7 3.5, 6.5 9, 3.5 8.5, 3 3))", "")]
#[case::across_the_arms(COURT, "POLYGON ((-1 5, 11 5.5, 10.5 7, -0.5 6.5, -1 5))", "i")]
fn an_area_is_asked_for(#[case] document: &str, #[case] query: &str, #[case] expected: &str) {
    assert_eq!(relations(&json!(document), &json!(query)), expected);
}

#[rstest]
#[case::point_in_it("POINT (2 3)", "iw")]
#[case::point_west("POINT (-1 3)", "")]
#[case::point_east("POINT (11 3)", "")]
#[case::point_south("POINT (3 -1)", "")]
#[case::point_north("POINT (3 11)", "")]
#[case::line_through("LINESTRING (-1 3, 11 4)", "i")]
#[case::line_past_a_corner("LINESTRING (7 -5, 16 5)", "")]
#[case::line_over_a_corner("LINESTRING (7 -1, 11 5)", "i")]
#[case::in_it("BBOX (1, 2, 4, 3)", "iw")]
#[case::around_it("POLYGON ((-9 -8, 29 -7, 28 29, -7 28, -9 -8))", "ic")]
#[case::over_it("POLYGON ((-9 2, 29 3, 28 4, -7 3, -9 2))", "i")]
#[case::itself(SQUARE, "iw")]
fn a_rectangle_is_asked_for(#[case] document: &str, #[case] expected: &str) {
    assert_eq!(
        relations(&json!(document), &json!("BBOX (0, 10, 10, 0)")),
        expected
    );
}

#[rstest]
#[case::point_in_it("POINT (3.5 3)", "iw")]
#[case::point_beside_it("POINT (4.5 3)", "")]
#[case::line_in_it("LINESTRING (3 3, 3.5 3.5)", "iw")]
#[case::line_through_it("LINESTRING (0 3, 9 3.5)", "i")]
#[case::line_beside_it("LINESTRING (0 0, 6 0)", "")]
#[case::line_towards_it("LINESTRING (0 3, 1.5 3)", "")]
#[case::around_it(SQUARE, "ic")]
#[case::over_its_edge("POLYGON ((3.5 -1, 13.5 -1, 13.5 9, 3.5 9, 3.5 -1))", "i")]
#[case::area_through_it("POLYGON ((0 2.5, 9 2.6, 9 3.4, 0 3.5, 0 2.5))", "i")]
#[case::hole_around_it(
    "POLYGON ((-9 -9, 29 -8, 28 29, -8 28, -9 -9), (0 0, 0 6, 6 6, 6 0, 0 0))",
    ""
)]
fn a_circle_is_asked_for(#[case] document: &str, #[case] expected: &str) {
    // About one degree around.
    let circle = json!({"type": "circle", "coordinates": [3, 3], "radius": "111km"});
    assert_eq!(relations(&json!(document), &circle), expected);
}

#[rstest]
#[case::rectangle(json!({"type": "envelope", "coordinates": [[170, 5], [-170, -5]]}))]
#[case::area(json!({"type": "polygon", "coordinates": [[[170, -5], [-170, -5.5], [-171, 5], [171, 5.5], [170, -5]]]}))]
#[case::area_past_it(json!("POLYGON ((170 -5, 190 -5.5, 189 5, 171 5.5, 170 -5))"))]
#[case::area_far_past_it(json!("POLYGON ((-190 -5, -170 -5.5, -171 5, -189 5.5, -190 -5))"))]
#[case::circle(json!({"type": "circle", "coordinates": [180, 0], "radius": "900km"}))]
#[case::circle_on_the_other_side(json!({"type": "circle", "coordinates": [-179.9, 0], "radius": "900km"}))]
fn the_antimeridian_is_crossed(#[case] query: Value) {
    for (document, expected) in [
        (json!("POINT (175 1)"), "iw"),
        (json!("POINT (-175 1)"), "iw"),
        (json!("POINT (0 1)"), ""),
        (json!("POINT (160 1)"), ""),
        (json!("LINESTRING (176 1, 177 2)"), "iw"),
        (json!("LINESTRING (0 1, 177 2)"), "i"),
        (json!("LINESTRING (-90 1, -177 2)"), "i"),
        (json!("LINESTRING (-90 1, 90 2)"), ""),
    ] {
        assert_eq!(relations(&document, &query), expected, "{document}");
    }
}

#[test]
fn a_circle_with_a_pole_has_all_longitudes() {
    let circle = json!({"type": "circle", "coordinates": [0, 89], "radius": "300km"});
    let pieces = indexed(&json!("POINT (180 89.5)"));
    let parts = asked(&circle);
    assert!(Relation::Within.holds(&parts, &pieces, Surface::Globe));
    assert!(Relation::Within.may_hold(&parts, [180.0, 180.0, 89.5, 89.5]));
    assert!(!Relation::Within.may_hold(&parts, [180.0, 180.0, 80.0, 80.0]));
}

#[rstest]
#[case::beside(Relation::Intersects, "BBOX (0, 1, 1, 0)", [2.0, 3.0, 0.0, 1.0], false)]
#[case::above(Relation::Intersects, "BBOX (0, 1, 1, 0)", [0.0, 1.0, 2.0, 3.0], false)]
#[case::over(Relation::Intersects, "BBOX (0, 1, 1, 0)", [0.5, 3.0, 0.5, 3.0], true)]
#[case::one_of_two(Relation::Disjoint, "MULTIPOINT (0 0, 5 5)", [4.0, 6.0, 4.0, 6.0], true)]
#[case::has_one_of_two(Relation::Contains, "MULTIPOINT (0 0, 5 5)", [4.0, 6.0, 4.0, 6.0], false)]
#[case::has_both(Relation::Contains, "MULTIPOINT (0 0, 5 5)", [-1.0, 6.0, -1.0, 6.0], true)]
fn the_boxes_are_compared_first(
    #[case] relation: Relation,
    #[case] query: &str,
    #[case] bounds: [f64; 4],
    #[case] expected: bool,
) {
    assert_eq!(relation.may_hold(&asked(&json!(query)), bounds), expected);
}

#[test]
fn a_query_without_parts_matches_nothing() {
    let pieces = indexed(&json!("POINT (1 2)"));
    for relation in [Relation::Intersects, Relation::Disjoint, Relation::Within] {
        assert!(
            !relation.holds(&[], &pieces, Surface::Globe),
            "{relation:?}"
        );
    }
    assert!(!Relation::Contains.may_hold(&[], [0.0; 4]));
}

/// Numbers from 0 to 1 that look random.
struct Numbers(u32);

impl Numbers {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / f64::from(1_u32 << 24)
    }

    /// A ring of `count` places around one within 5 degrees of 0, which does not cross itself.
    fn ring(&mut self, count: u32) -> Vec<Spot> {
        let [x, y, size] = [
            self.next() * 10.0 - 5.0,
            self.next() * 10.0 - 5.0,
            1.0 + self.next() * 6.0,
        ];
        let place = |at: u32, far: f64| {
            let angle = std::f64::consts::TAU * f64::from(at) / f64::from(count);
            [x + size * far * angle.cos(), y + size * far * angle.sin()]
        };
        (0..count)
            .map(|at| place(at, 0.3 + 0.7 * self.next()))
            .collect()
    }
}

/// Whether `spot` is in the ring, by counting the sides west of it.
fn is_inside(ring: &[Spot], [x, y]: Spot) -> bool {
    let next = ring.iter().cycle().skip(1);
    let crossed = ring.iter().zip(next).filter(|([ax, ay], [bx, by])| {
        (*ay > y) != (*by > y) && ax + (y - ay) / (by - ay) * (bx - ax) < x
    });
    crossed.count() % 2 == 1
}

fn polygon(ring: &[Spot]) -> Value {
    let closed: Vec<Spot> = ring.iter().chain(ring.first()).copied().collect();
    json!({"type": "polygon", "coordinates": [closed]})
}

#[test]
fn many_rings_have_the_places_inside_them() {
    let mut numbers = Numbers(187);
    for count in [3, 4, 7, 8, 9, 40, 200] {
        let ring = numbers.ring(count);
        let edges: Edges = ring_of(&ring);
        let pieces = indexed(&polygon(&ring));
        for _ in 0..200 {
            let spot = [numbers.next() * 24.0 - 12.0, numbers.next() * 24.0 - 12.0];
            let expected = is_inside(&ring, spot);
            assert_eq!(edges.enclose(spot), expected, "{count} {spot:?}");
            let point = asked(&json!({"type": "point", "coordinates": spot}));
            assert_eq!(
                Relation::Contains.holds(&point, &pieces, Surface::Globe),
                expected
            );
        }
    }
}

#[test]
fn many_areas_lie_to_each_other_both_ways_alike() {
    let mut numbers = Numbers(42);
    let mut counts = [0; 3];
    for round in 0..400 {
        let (one, other) = (numbers.ring(3 + round % 9), numbers.ring(3 + round % 40));
        let small =
            |ring: &[Spot]| -> Vec<Spot> { ring.iter().map(|[x, y]| [x * 0.3, y * 0.3]).collect() };
        for (one, other) in [
            (one.clone(), small(&other)),
            (small(&one), other.clone()),
            (one, other),
        ] {
            let there = relations(&polygon(&one), &polygon(&other));
            let back = relations(&polygon(&other), &polygon(&one));
            assert_eq!(there.contains('i'), back.contains('i'), "{round}");
            assert_eq!(there.contains('w'), back.contains('c'), "{round}");
            assert_eq!(there.contains('c'), back.contains('w'), "{round}");
            // One is in the other when all of its places are, and no sides cross.
            let is_in = |inner: &[Spot], outer: &[Spot]| {
                let outer = ring_of(outer);
                let next = inner.iter().cycle().skip(1);
                inner
                    .iter()
                    .zip(next)
                    .all(|(from, to)| outer.enclose(*from) && !outer.are_met((*from, *to), true))
            };
            assert_eq!(there.contains('w'), is_in(&one, &other), "{round}");
            assert_eq!(there.contains('c'), is_in(&other, &one), "{round}");
            for (count, letter) in counts.iter_mut().zip(['i', 'w', 'c']) {
                *count += i32::from(there.contains(letter));
            }
        }
    }
    // Enough of each to say something.
    assert!(counts.iter().all(|count| *count > 20), "{counts:?}");
}

#[test]
fn segments_that_only_lie_on_one_line_do_not_meet() {
    let of = |from: Spot, to: Spot| Edges::of(vec![(from, to)]);
    let edges = of([0.0, 0.0], [2.0, 2.0]);
    assert!(edges.are_met(([1.0, 1.0], [3.0, 3.0]), false));
    assert!(edges.are_met(([2.0, 2.0], [3.0, 5.0]), false));
    assert!(!edges.are_met(([2.0, 2.0], [3.0, 5.0]), true));
    assert!(!edges.are_met(([3.0, 3.0], [4.0, 4.0]), false));
    assert!(edges.have([1.0, 1.0]));
    assert!(!edges.have([3.0, 3.0]));
}

#[test]
fn a_point_has_no_inside() {
    let point = Flat::of(&Piece::Point([0, 0]), Surface::Globe);
    assert!(!ring_of(&[[1.0, 1.0], [2.0, 1.0], [2.0, 2.0]]).touch(&point));
    assert!(ring_of(&[[-1.0, -1.0], [2.0, -1.0], [0.0, 2.0]]).cover(&point));
}

#[rstest]
#[case::north([0.0, 60.0], 10.0, [-20.322, 20.322, 50.0, 70.0])]
#[case::south([-100.0, -60.0], 10.0, [-120.322, -79.678, -70.0, -50.0])]
#[case::north_pole([0.0, 85.0], 10.0, [-180.0, 180.0, 75.0, 95.0])]
#[case::south_pole([0.0, -85.0], 10.0, [-180.0, 180.0, -95.0, -75.0])]
#[case::over_the_antimeridian_east([170.0, 60.0], 10.0, [-180.0, 180.0, 50.0, 70.0])]
#[case::over_the_antimeridian_west([-170.0, 60.0], 10.0, [-180.0, 180.0, 50.0, 70.0])]
fn a_circle_has_a_box(#[case] at: Spot, #[case] degrees: f64, #[case] expected: [f64; 4]) {
    let centre = crate::geo::Point {
        lat: at[1],
        lon: at[0],
    };
    let metres = degrees.to_radians() * crate::geo::EARTH_RADIUS;
    let found = Area::Circle { centre, metres }.bounds();
    for (found, expected) in found.iter().zip(expected) {
        assert!((found - expected).abs() < 0.001, "{found} {expected}");
    }
}

/// Lines beside the antimeridian with both ends far from a circle on its other side.
#[rstest]
#[case::east(175, "LINESTRING (-178 -20, -178 20)", "i")]
#[case::west(-175, "LINESTRING (178 -20, 178 20)", "i")]
#[case::too_far_east(175, "LINESTRING (-170 -20, -170 20)", "")]
fn a_circle_reaches_over_the_antimeridian(
    #[case] lon: i32,
    #[case] line: &str,
    #[case] expected: &str,
) {
    let circle = json!({"type": "circle", "coordinates": [lon, 0], "radius": "900km"});
    assert_eq!(relations(&json!(line), &circle), expected);
}

#[test]
fn the_nearest_place_is_between_the_ends() {
    let side = ([1.0, 2.0], [5.0, 4.0]);
    let [x, y] = nearest(side, [2.0, 5.0]).unwrap();
    assert!((x - 3.0).abs() < 1e-9 && (y - 3.0).abs() < 1e-9, "{x} {y}");
    assert_eq!(nearest(side, [0.0, 0.0]), None);
    assert_eq!(nearest(side, [9.0, 9.0]), None);
}

#[rstest]
#[case::west([-2.0, -1.0, 0.0, 1.0], true)]
#[case::east([2.0, 3.0, 0.0, 1.0], true)]
#[case::south([0.0, 1.0, -2.0, -1.0], true)]
#[case::north([0.0, 1.0, 2.0, 3.0], true)]
#[case::touching([1.0, 2.0, 1.0, 2.0], false)]
#[case::inside([0.2, 0.4, 0.2, 0.4], false)]
fn boxes_are_apart(#[case] other: [f64; 4], #[case] expected: bool) {
    let own = [0.0, 1.0, 0.0, 1.0];
    assert_eq!(is_apart(&own, &other), expected);
    assert_eq!(is_apart(&other, &own), expected);
}

#[test]
fn a_segment_that_ends_on_another_does_not_cross_it() {
    let (long, short) = (([0.0, 0.0], [4.0, 0.0]), ([2.0, 0.0], [2.0, 3.0]));
    for (one, other) in [(long, short), (short, long)] {
        assert!(meet(one, other, false));
        assert!(!meet(one, other, true));
    }
    assert!(meet(long, ([2.0, -1.0], [2.0, 3.0]), true));
}

#[rstest]
#[case::inside([[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]], [1.0, 1.0], true)]
#[case::the_other_way_round([[0.0, 0.0], [0.0, 4.0], [4.0, 0.0]], [1.0, 1.0], true)]
#[case::beside_a_side([[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]], [3.0, 3.0], false)]
#[case::flat([[0.0, 0.0], [2.0, 2.0], [4.0, 4.0]], [3.0, 3.0], true)]
#[case::before_a_flat_one([[0.0, 0.0], [2.0, 2.0], [4.0, 4.0]], [-1.0, -1.0], false)]
#[case::past_a_flat_one([[0.0, 0.0], [2.0, 2.0], [4.0, 4.0]], [5.0, 5.0], false)]
fn a_triangle_has_places(#[case] corners: [Spot; 3], #[case] spot: Spot, #[case] expected: bool) {
    let piece = Flat {
        corners: corners.to_vec(),
        edges: vec![true; 3],
    };
    assert_eq!(piece.has(spot), expected);
}

#[test]
fn places_beside_the_corners_of_a_ring_are_told_apart() {
    let ring = [
        [0.0, 0.0],
        [8.0, 0.0],
        [8.0, 6.0],
        [6.0, 2.0],
        [4.0, 4.0],
        [3.0, 3.0],
        [2.0, 6.0],
    ];
    let edges = ring_of(&ring);
    let mut counts = [0; 2];
    for (x, y) in (-2..=20).flat_map(|x| (-2..=14).map(move |y| (x, y))) {
        let spot = [f64::from(x) / 2.0, f64::from(y) / 2.0];
        let expected = edges.have(spot) || is_inside(&ring, spot);
        assert_eq!(edges.enclose(spot), expected, "{spot:?}");
        counts[usize::from(expected)] += 1;
    }
    assert!(counts.iter().all(|count| *count > 50), "{counts:?}");
}

#[test]
fn a_piece_touches_a_ring() {
    let ring = ring_of(&[[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]]);
    let piece = |corners: &[Spot]| Flat {
        corners: corners.to_vec(),
        edges: vec![true; corners.len()],
    };
    assert!(ring.touch(&piece(&[[1.0, 1.0]])));
    assert!(ring.touch(&piece(&[[-1.0, 1.0], [5.0, 1.0]])));
    assert!(ring.touch(&piece(&[[-9.0, -9.0], [29.0, -9.0], [-9.0, 29.0]])));
    assert!(!ring.touch(&piece(&[[5.0, 1.0], [6.0, 1.0]])));
}

#[test]
fn sides_that_only_just_cross_are_let_pass() {
    let edges = Edges::of(vec![([0.0, 0.0], [100.0, 0.0])]);
    assert!(edges.are_crossed(([50.0, -3.0], [50.0, 9.0]), 2.0));
    assert!(edges.are_crossed(([50.0, 9.0], [50.0, -3.0]), 2.0));
    assert!(!edges.are_crossed(([50.0, -1.0], [50.0, 9.0]), 2.0));
    assert!(!edges.are_crossed(([99.0, -9.0], [99.0, 9.0]), 2.0));
    assert!(!edges.are_crossed(([150.0, -9.0], [150.0, 9.0]), 2.0));
    assert!(!edges.are_crossed(([50.0, 3.0], [50.0, 9.0]), 2.0));
}

#[test]
fn a_rectangle_without_a_width_is_a_line() {
    let line = json!({"type": "envelope", "coordinates": [[5, 4], [5, 2]]});
    assert_eq!(relations(&json!("POINT (100 3)"), &line), "");
    assert_eq!(relations(&json!("LINESTRING (4 3, 6 3)"), &line), "i");
}
