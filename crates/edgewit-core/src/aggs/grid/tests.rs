use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

fn cells(name: &str, body: &Value) -> Cells {
    let mut all = json!({"field": "at"});
    all.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    match kind_of(name, &all) {
        Ok(AggKind::Grid(cells)) => cells,
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::geohash_by_default("geohash_grid", json!({}), 5)]
#[case::tile_by_default("geotile_grid", json!({}), 7)]
#[case::text("geohash_grid", json!({"precision": "3"}), 3)]
#[case::fraction("geotile_grid", json!({"precision": 3.7}), 3)]
#[case::distance("geohash_grid", json!({"precision": "10km"}), 5)]
#[case::coarsest_tile("geotile_grid", json!({"precision": 0}), 0)]
#[case::finest_tile("geotile_grid", json!({"precision": 29}), 29)]
#[case::hexagon_by_default("geohex_grid", json!({}), 5)]
#[case::coarsest_hexagon("geohex_grid", json!({"precision": 0}), 0)]
#[case::finest_hexagon("geohex_grid", json!({"precision": "15"}), 15)]
#[case::finest_geohash("geohash_grid", json!({"precision": 12}), 12)]
fn a_precision_reads_as_a_number_or_a_distance(
    #[case] name: &str,
    #[case] body: Value,
    #[case] precision: u8,
) {
    let cells = cells(name, &body);

    assert_eq!((cells.precision, cells.name()), (precision, name));
}

#[rstest]
#[case::corners(json!({"top_left": "61,24", "bottom_right": [25, 60]}))]
#[case::sides(json!({"top": 61, "left": "24", "bottom": 60, "right": 25}))]
#[case::text(json!({"wkt": "BBOX (24, 25, 61, 60)"}))]
fn a_box_reads_in_every_form(#[case] given: Value) {
    let cells = cells("geotile_grid", &json!({"bounds": given}));

    let expected = Bounds {
        top: 61.0,
        left: 24.0,
        bottom: 60.0,
        right: 25.0,
    };
    assert_eq!(cells.bounds, Some(expected));
}

#[test]
fn half_a_box_is_none() {
    let cells = cells(
        "geotile_grid",
        &json!({"bounds": {"top_left": "61,24"}, "size": 3}),
    );

    assert_eq!((cells.bounds, cells.size), (None, 3));
}

#[rstest]
#[case::coarse("geohash_grid", json!({"precision": 0}), "Invalid geohash aggregation precision of 0. Must be between 1 and 12.")]
#[case::fine("geotile_grid", json!({"precision": 30}), "Invalid geotile_grid precision of 30. Must be between 0 and 29.")]
#[case::fine_hexagon("geohex_grid", json!({"precision": 16}), "Invalid precision of 16 . Must be between 0 and 15.")]
#[case::hexagon_by_distance("geohex_grid", json!({"precision": "10km"}), "For input string: \"10km\"")]
#[case::short_distance("geohash_grid", json!({"precision": "1mm"}), "Invalid geohash aggregation precision of 15. Must be between 1 and 12.")]
#[case::corner("geohash_grid", json!({"bounds": {"foo": 1}}), "failed to parse bounding box. unexpected field [foo]")]
#[case::side("geohash_grid", json!({"bounds": {"top": "x"}}), "numeric value expected in [top]")]
#[case::circle("geohash_grid", json!({"bounds": {"wkt": "CIRCLE(1, 2, 3, 4)"}}), "failed to parse WKT bounding box")]
#[case::three_sides("geohash_grid", json!({"bounds": {"wkt": "BBOX(1, 2, 3)"}}), "failed to parse WKT bounding box")]
#[case::format("geohex_grid", json!({"field": "at", "format": "0"}), "[1:43] [geohex_grid] unknown field [format]")]
fn a_bad_grid_is_refused(#[case] name: &str, #[case] body: Value, #[case] why: &str) {
    assert_eq!(cause(kind_of(name, &body)), why);
}

/// Hexagons as OpenSearch 3.10.1 has them; the compat test (`hexagons.rs`) asks it the same list again.
const HEXAGONS: &str = include_str!("hexagons.json");

#[test]
fn places_are_in_the_hexagons_that_opensearch_finds() {
    let list: Value = serde_json::from_str(HEXAGONS).unwrap();
    let places = list["places"].as_array().unwrap();
    assert!(!places.is_empty());
    for place in places {
        let at = |index: usize| place[index].as_f64().unwrap();
        let point = geo::Point {
            lat: at(0),
            lon: at(1),
        };
        for precision in 0..=15 {
            let name = place[2][usize::from(precision)].as_str().unwrap();
            let cell = Grid::Hexagon.cell(&point.stored(), precision);
            assert_eq!(Grid::Hexagon.name(cell), name, "{point:?}");
            assert_eq!(Grid::Hexagon.named(name), Some((precision, cell)));
        }
    }
}
