use super::*;

const HELSINKI: Point = Point {
    lat: 60.17,
    lon: 24.94,
};
const TURKU: Point = Point {
    lat: 60.45,
    lon: 22.27,
};

fn from_helsinki(is_plane: bool, unit: f64) -> f64 {
    let distance = Distance {
        origin: HELSINKI,
        is_plane,
        unit,
    };
    distance.to(&TURKU)
}

#[test]
fn units_have_long_and_short_names() {
    assert_eq!(unit("km"), Some(1000.0));
    assert_eq!(unit("nauticalmiles"), Some(1852.0));
    assert_eq!(unit("m"), Some(1.0));
    assert_eq!(unit("parsec"), None);
}

#[test]
fn a_distance_is_in_its_unit() {
    let km = from_helsinki(false, 1000.0);
    assert!((150.3007..150.3008).contains(&km), "{km}");
    let miles = from_helsinki(false, 1609.344);
    assert!((miles * 1.609_344 - km).abs() < 1e-9);
}

#[test]
fn a_plane_is_a_little_off() {
    let (arc, plane) = (from_helsinki(false, 1.0), from_helsinki(true, 1.0));
    assert!(
        (0.001..20.0).contains(&(arc - plane).abs()),
        "{arc} {plane}"
    );
}
