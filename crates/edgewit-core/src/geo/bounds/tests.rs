use rstest::rstest;
use serde_json::{Value, json};

use super::{Bounds, CORNERS, Point, Sides};

fn boxed(corners: [(&str, Value, Point); 2]) -> Option<Bounds> {
    let mut sides = Sides::default();
    for (name, value, point) in corners {
        sides.corner(name, &value, point);
    }
    sides.bounds()
}

const SOUTH_WEST: Point = Point { lat: 1.0, lon: 2.0 };
const NORTH_EAST: Point = Point { lat: 3.0, lon: 4.0 };
const NORTH_WEST: Point = Point { lat: 3.0, lon: 2.0 };
const SOUTH_EAST: Point = Point { lat: 1.0, lon: 4.0 };

#[rstest]
#[case::one_way(("top_left", NORTH_WEST), ("bottom_right", SOUTH_EAST))]
#[case::the_other(("top_right", NORTH_EAST), ("bottom_left", SOUTH_WEST))]
fn two_corners_make_a_box(#[case] one: (&str, Point), #[case] other: (&str, Point)) {
    let found = boxed([(one.0, json!([]), one.1), (other.0, json!([]), other.1)]);

    let expected = Bounds {
        top: 3.0,
        left: 2.0,
        bottom: 1.0,
        right: 4.0,
    };
    assert_eq!(found, Some(expected));
}

/// The cell `s0` goes from 0 to 5.625 degrees north and to 11.25 degrees east.
#[rstest]
#[case::one_way("top_left", "bottom_right")]
#[case::the_other("top_right", "bottom_left")]
fn a_geohash_stands_for_that_corner_of_its_cell(#[case] one: &str, #[case] other: &str) {
    let corner = Point { lat: 0.0, lon: 0.0 };

    let found = boxed([(one, json!("s0"), corner), (other, json!("s0"), corner)]);

    let expected = Bounds {
        top: 5.625,
        left: 0.0,
        bottom: 0.0,
        right: 11.25,
    };
    assert_eq!(found, Some(expected));
}

#[test]
fn a_box_needs_every_side() {
    let mut sides = Sides::default();
    for name in ["top", "left", "bottom", "right"] {
        assert_eq!(sides.bounds(), None, "before {name}");
        *sides.side(name).unwrap() = Some(1.0);
    }
    assert!(sides.bounds().is_some());
    assert!(CORNERS.iter().all(|corner| sides.side(corner).is_none()));
}
