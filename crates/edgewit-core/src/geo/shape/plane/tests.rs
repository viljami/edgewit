//! How a flat map keeps its coordinates.

use rstest::rstest;

use super::{place, rounded, spot};

#[rstest]
#[case::digits_of_a_float([0.1, 16_777_217.0], [0.100_000_001_490_116_12, 16_777_216.0])]
#[case::negative_zero([-0.0, 0.0], [0.0, 0.0])]
#[case::largest([3.402_823_466_385_288_6e38, -3.402_823_466_385_288_6e38], [f32::MAX.into(), f32::MIN.into()])]
fn a_place_is_kept_as_floats(#[case] given: [f64; 2], #[case] kept: [f64; 2]) {
    let found = place(spot(rounded(given).unwrap()));
    assert_eq!(found.map(f64::to_bits), kept.map(f64::to_bits));
}

#[rstest]
#[case::x([1e39, 0.0], "Infinity")]
#[case::y([0.0, -1e39], "-Infinity")]
#[case::first_of_two([f64::NAN, 1e39], "NaN")]
fn a_coordinate_past_a_float_is_refused(#[case] given: [f64; 2], #[case] shown: &str) {
    let expected = format!(
        "invalid value {shown}; must be between -3.4028234663852886E38 and 3.4028234663852886E38"
    );
    assert_eq!(rounded(given).unwrap_err().reason, expected);
}

#[test]
fn the_kept_numbers_go_up_as_the_coordinates_do() {
    let numbers = [
        f32::MIN,
        -500.5,
        -1.0,
        -1e-40,
        0.0,
        1e-40,
        0.5,
        1.0,
        7e30,
        f32::MAX,
    ];
    let kept = numbers.map(|number| spot([number, 0.0])[0]);
    assert!(kept.is_sorted_by(|one, next| one < next), "{kept:?}");
}
