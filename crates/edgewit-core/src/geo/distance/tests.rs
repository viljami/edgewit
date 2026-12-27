use rstest::rstest;

use super::*;
use crate::error::ErrorKind;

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

#[rstest]
#[case::km("200km", 200_000.0)]
#[case::kilometres("1.5 kilometers", 1500.0)]
#[case::metres_word("15meters", 15.0)]
#[case::one_letter("15m", 15.0)]
#[case::millimetres("15mm", 0.015)]
#[case::centimetres("200centimeters", 2.0)]
#[case::miles("1mi", 1609.344)]
#[case::nautical("2nmi", 3704.0)]
#[case::nautical_capitals("2NM", 3704.0)]
#[case::yards("10yards", 9.144)]
#[case::feet("10ft", 3.048)]
#[case::inches("100in", 2.54)]
#[case::blanks(" 12 ", 12.0)]
fn a_distance_reads_in_metres(#[case] text: &str, #[case] expected: f64) {
    assert_eq!(metres(text), Ok(expected));
}

#[rstest]
#[case::bare("12", 12_000.0)]
#[case::its_own_unit("12m", 12.0)]
fn a_bare_number_is_in_the_unit_of_the_query(#[case] text: &str, #[case] expected: f64) {
    assert_eq!(metres_in(text, 1000.0), Ok(expected));
}

#[rstest]
#[case::a_word("x", r#"For input string: "x""#)]
#[case::another_unit("12parsec", r#"For input string: "12parsec""#)]
#[case::a_unit_alone("km", "empty String")]
#[case::nothing("", "empty String")]
fn a_distance_without_a_number_is_refused(#[case] text: &str, #[case] why: &str) {
    assert_eq!(
        metres(text),
        Err(IndexError::of(ErrorKind::NumberFormatException, why))
    );
}
