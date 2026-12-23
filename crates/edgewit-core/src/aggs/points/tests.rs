use rstest::rstest;
use serde_json::json;

use super::*;

/// The points at `(lat, lon)`.
fn of(points: &[(f64, f64)]) -> Points {
    let mut found = Points::default();
    for (lat, lon) in points {
        found.add(&Point {
            lat: *lat,
            lon: *lon,
        });
    }
    found
}

#[rstest]
#[case::east(&[(1.0, 10.0), (3.0, 0.0)], true, (0.0, 10.0))]
#[case::west(&[(1.0, -10.0), (3.0, -20.0)], true, (-20.0, -10.0))]
#[case::over_the_prime_meridian(&[(1.0, -10.0), (3.0, 20.0)], true, (-10.0, 20.0))]
#[case::over_the_180th(&[(1.0, -170.0), (3.0, 160.0)], true, (160.0, -170.0))]
#[case::around_the_world(&[(1.0, -170.0), (3.0, 160.0)], false, (-170.0, 160.0))]
#[case::equally_wide(&[(1.0, -90.0), (3.0, 90.0)], true, (-90.0, 90.0))]
fn a_box_takes_the_shorter_way(
    #[case] points: &[(f64, f64)],
    #[case] wraps: bool,
    #[case] (left, right): (f64, f64),
) {
    let shown = of(points).shown_bounds(wraps);
    assert_eq!(
        shown,
        json!({"bounds": {
            "top_left": {"lat": 3.0, "lon": left}, "bottom_right": {"lat": 1.0, "lon": right},
        }})
    );
}

#[test]
fn shards_add_up() {
    let mut points = of(&[(1.0, 10.0)]);
    points.merge(&of(&[(5.0, -20.0), (6.0, -50.0)]));
    points.merge(&Points::default());
    assert_eq!(
        points.shown_centroid(),
        json!({"count": 3, "location": {"lat": 4.0, "lon": -20.0}})
    );
    let bounds = points.shown_bounds(true);
    assert_eq!(
        ["top", "left", "bottom", "right"].map(|side| value(&bounds, side)),
        [6.0, -50.0, 1.0, 10.0].map(Some)
    );
}

#[test]
fn without_points_there_is_no_place() {
    let none = Points::default();
    assert_eq!(none.shown_bounds(true), json!({}));
    assert_eq!(none.shown_centroid(), json!({"count": 0}));
    assert!(value(&json!({}), "top").unwrap().is_nan());
    assert!(value(&json!({"count": 0}), "lat").unwrap().is_nan());
}

#[test]
fn a_path_names_the_values_of_its_own_kind() {
    let centre = of(&[(1.0, 2.0)]).shown_centroid();
    assert_eq!(
        ["lat", "lon", "count"].map(|key| value(&centre, key)),
        [1.0, 2.0, 1.0].map(Some)
    );
    assert_eq!(value(&centre, "top"), None);
    assert_eq!(value(&of(&[(1.0, 2.0)]).shown_bounds(true), "lat"), None);
    assert_eq!(value(&centre, "zz"), None);
}
