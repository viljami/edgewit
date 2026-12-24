use rstest::rstest;
use serde_json::{Value, json};

use super::{java_float, kept, number, read};

#[rstest]
#[case::whole(json!(3), 3.0)]
#[case::fraction(json!(0.5), 0.5)]
#[case::text(json!("10.5"), 10.5)]
#[case::text_with_exponent(json!("1e2"), 100.0)]
fn numbers_and_texts_are_read(#[case] value: Value, #[case] expected: f32) {
    assert_eq!(read(&value).unwrap().to_bits(), expected.to_bits());
}

#[test]
fn a_text_that_is_no_number_is_refused() {
    let refused = read(&json!("x")).unwrap_err();
    assert_eq!(refused.reason, "For input string: \"x\"");
}

/// The lower 15 bits are cut, which never makes a number larger.
#[rstest]
#[case::exact(3.0, 3.0)]
#[case::power_of_2(1024.0, 1024.0)]
#[case::rounded(10.7, 10.6875)]
#[case::large(12_345.678, 12_320.0)]
fn a_number_keeps_17_bits(#[case] given: f32, #[case] expected: f32) {
    let bits = kept(given, false, "f", "_feature").unwrap();
    assert_eq!(number(bits).to_bits(), expected.to_bits());
}

#[test]
fn less_is_kept_as_its_inverse() {
    let bits = kept(4.0, true, "f", "_feature").unwrap();
    assert_eq!(number(bits).to_bits(), 0.25_f32.to_bits());
}

#[rstest]
#[case::zero(0.0, false, "a positive normal float, got: 0.0")]
#[case::negative(-1.0, false, "a positive normal float, got: -1.0")]
#[case::too_small(f32::MIN_POSITIVE / 2.0, false, "a positive normal float, got: 5.877472E-39")]
#[case::infinite(f32::INFINITY, false, "finite, got: Infinity")]
#[case::no_number(f32::NAN, false, "finite, got: NaN")]
#[case::inverse_of_zero(0.0, true, "finite, got: Infinity")]
#[case::inverse_of_the_infinite(f32::INFINITY, true, "a positive normal float, got: 0.0")]
fn numbers_out_of_range_are_refused(#[case] given: f32, #[case] less: bool, #[case] why: &str) {
    let refused = kept(given, less, "a", "s").unwrap_err();
    let expected = format!("featureValue must be {why} for feature a on field s");
    assert!(refused.reason.starts_with(&expected), "{}", refused.reason);
}

#[test]
fn the_smallest_number_is_kept() {
    assert!(kept(f32::MIN_POSITIVE, false, "a", "s").is_ok());
}

#[rstest]
#[case::whole(2.0, "2.0")]
#[case::fraction(0.1, "0.1")]
#[case::large(1e10, "1.0E10")]
#[case::infinite(f32::NEG_INFINITY, "-Infinity")]
fn floats_are_shown_as_java_does(#[case] number: f32, #[case] expected: &str) {
    assert_eq!(java_float(number), expected);
}
