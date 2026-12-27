//! How shapes on a flat map are cut. Random ones were held against OpenSearch (ADR 0298).

use rstest::rstest;
use serde_json::{Value, json};

use super::super::{Indexable, Piece, decode};
use crate::geo::shape::{Reading, Surface, plane::place, read};

fn cut(shape: &Value) -> Result<Vec<Piece>, String> {
    let how = Reading {
        right: true,
        coerce: false,
        ignore_z: true,
        on: Surface::Plane,
    };
    let shape = Indexable::on_plane(&read(shape, how).unwrap());
    shape
        .map(|shape| decode(&shape.code))
        .map_err(|error| error.reason)
}

/// The area of the triangles, and the length of their sides that are edges.
fn measured(pieces: &[Piece]) -> (f64, f64) {
    let (mut area, mut length) = (0.0, 0.0);
    for piece in pieces {
        let Piece::Triangle(corners, sides) = piece else {
            panic!("{piece:?}");
        };
        let [a, b, c] = corners.map(place);
        area += ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0;
        for ((from, to), is_edge) in [(a, b), (b, c), (c, a)].into_iter().zip(sides) {
            if *is_edge {
                length += (to[0] - from[0]).hypot(to[1] - from[1]);
            }
        }
    }
    (area, length)
}

fn is_near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= expected * 1e-6
}

#[rstest]
#[case::square("POLYGON ((0 0, 1000 0, 1000 1000, 0 1000, 0 0))", 1e6, 4e3)]
#[case::other_way_around("POLYGON ((0 0, 0 1000, 1000 1000, 1000 0, 0 0))", 1e6, 4e3)]
#[case::place_on_the_way("POLYGON ((0 0, 500 0, 1000 0, 1000 1000, 0 1000, 0 0))", 1e6, 4e3)]
#[case::hole(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (4 4, 6 4, 6 6, 4 6, 4 4))",
    96.0,
    48.0
)]
#[case::flat_hole(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (4 4, 5 4, 6 4, 4 4))",
    100.0,
    40.0
)]
#[case::around_zero(
    "POLYGON ((-0.5 -0.5, 0.5 -0.5, 0.5 0.5, -0.5 0.5, -0.5 -0.5))",
    1.0,
    4.0
)]
#[case::two(
    "MULTIPOLYGON (((0 0, 2 0, 2 2, 0 2, 0 0)), ((9 9, 12 9, 12 12, 9 12, 9 9)))",
    13.0,
    20.0
)]
#[case::rectangle("BBOX (-20, 30, 5, -5)", 500.0, 120.0)]
#[case::small("POLYGON ((0 0, 1e-15 0, 1e-15 1e-15, 0 1e-15, 0 0))", 1e-30, 4e-15)]
#[case::large("POLYGON ((0 0, 1e15 0, 1e15 1e15, 0 1e15, 0 0))", 1e30, 4e15)]
#[case::away_from_zero(
    "POLYGON ((70000 70000, 70001 70000, 70001 70001, 70000 70001, 70000 70000))",
    1.0,
    4.0
)]
fn an_area_keeps_its_size_and_its_edges(
    #[case] shape: &str,
    #[case] area: f64,
    #[case] length: f64,
) {
    let found = measured(&cut(&json!(shape)).unwrap());
    assert!(
        is_near(found.0, area) && is_near(found.1, length),
        "{found:?}"
    );
}

const FLAT: &str = "at least three non-collinear points required";

#[rstest]
#[case::flat("POLYGON ((0 0, 10 0, 5 0, 0 0))", FLAT)]
#[case::crossed(
    "POLYGON ((0 0, 2 2, 2 0, 0 2, 0 0))",
    "Unable to Tessellate shape. Possible malformed shape detected."
)]
#[case::circle("CIRCLE (1 2 3)", "CIRCLE is not supported")]
#[case::hole_west_of_it(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (-9 1, -8 1, -8 2, -9 1))",
    "Illegal hole detected: [[-9.0, 1.0], [-8.0, 1.0], [-8.0, 2.0], [-9.0, 1.0]]"
)]
#[case::hole_above_it(
    "POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (1.25 20.125, 2.25 20.125, 2.25 21.125, 1.25 21.125, 1.25 20.125))",
    "Illegal hole detected: [[1.25, 20.125], [2.25, 20.125], [2.25, 21.125], [1.25, 21.125], [1.25, 20.125]]"
)]
fn what_has_no_inside_is_refused(#[case] shape: &str, #[case] reason: &str) {
    assert_eq!(cut(&json!(shape)).unwrap_err(), reason);
}

#[test]
fn a_long_hole_is_cut_short() {
    let hole = "20 20, 21 20, 21 21, 21 22, 21 23, 21 24, 20 24, 20 20";
    let shape = format!("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), ({hole}))");
    let expected = "Illegal hole detected: [[20.0, 20.0], [21.0, 20.0], [21.0, 21.0], [21.0, 22.0], \
                    [21.0, 23.0], [21.0, 24.0], [20.0, 24.0], [...";
    assert_eq!(cut(&json!(shape)).unwrap_err(), expected);
}

#[test]
fn points_and_lines_are_as_given() {
    let kept = |shape: &str| {
        let pieces = cut(&json!(shape)).unwrap();
        let corners = pieces
            .iter()
            .map(|piece| piece.corners().iter().copied().map(place).collect());
        corners.collect::<Vec<Vec<_>>>()
    };
    assert_eq!(
        kept("MULTIPOINT (1 2, -3 4)"),
        [[[1.0, 2.0]], [[-3.0, 4.0]]]
    );
    let two = kept("LINESTRING (1 2, 500 -700, 5 5)");
    assert_eq!(two.len(), 2);
    assert!(two[0].contains(&[500.0, -700.0]) && two[1].contains(&[500.0, -700.0]));
}
