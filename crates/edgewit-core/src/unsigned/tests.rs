use rstest::rstest;
use serde_json::{Value, json};

use super::{Refusal, Unsigned, cut, of, read, reason};

#[rstest]
#[case::zero("0", 0, false)]
#[case::negative_zero("-0.0", 0, false)]
#[case::signed("+5", 5, false)]
#[case::past_a_long("9223372036854775808", 9_223_372_036_854_775_808, false)]
#[case::largest("18446744073709551615", u64::MAX, false)]
#[case::leading_zeros("00018446744073709551615", u64::MAX, false)]
#[case::fraction("42.7", 42, true)]
#[case::fraction_of_zeros("42.00", 42, false)]
#[case::only_a_fraction(".5", 0, true)]
#[case::no_digits_after_the_point("7.", 7, false)]
#[case::exponent("1e19", 10_000_000_000_000_000_000, false)]
#[case::exponent_within_the_digits("1.2345E2", 123, true)]
#[case::exponent_past_the_digits("1.2e3", 1200, false)]
#[case::negative_exponent("1234e-2", 12, true)]
#[case::small("0.001e2", 0, true)]
#[case::small_and_whole("0.001e3", 1, false)]
fn numbers_that_fit(#[case] text: &str, #[case] whole: u64, #[case] fraction: bool) {
    assert_eq!(read(text), Ok(Unsigned { whole, fraction }));
}

#[rstest]
#[case::one_too_many("18446744073709551616")]
#[case::ten_times("184467440737095516150")]
#[case::exponent("1e20")]
#[case::huge_exponent("1e2000000000")]
#[case::negative("-1")]
#[case::negative_fraction("-0.5")]
fn numbers_that_do_not(#[case] text: &str) {
    assert_eq!(read(text), Err(Refusal::OutOfRange));
}

#[rstest]
#[case::empty("")]
#[case::sign("-")]
#[case::point(".")]
#[case::words("abc")]
#[case::space(" 5")]
#[case::suffix("5d")]
#[case::not_a_number("NaN")]
#[case::hexadecimal("0x5")]
#[case::no_exponent("5e")]
fn texts_that_are_no_number(#[case] text: &str) {
    assert_eq!(read(text), Err(Refusal::NoNumber));
}

#[rstest]
#[case::number(json!(7), Ok(7))]
#[case::text(json!("7"), Ok(7))]
#[case::flag(json!(true), Err(Refusal::NoNumber))]
fn json_values(#[case] value: Value, #[case] expected: Result<u64, Refusal>) {
    assert_eq!(of(&value).map(|read| read.whole), expected);
}

#[rstest]
#[case::fraction(json!(42.7), Some(42))]
#[case::largest(json!("18446744073709551615"), Some(u64::MAX))]
#[case::rounds_to_zero(json!(-0.5), Some(0))]
#[case::text_that_rounds_to_zero(json!("-0.5"), Some(0))]
#[case::negative(json!(-1), None)]
#[case::negative_with_a_fraction(json!(-1.5), None)]
#[case::two_minuses(json!("--0.5"), None)]
#[case::two_signs(json!("-+0.5"), None)]
#[case::flag(json!(true), None)]
fn documents_lose_the_fraction(#[case] value: Value, #[case] expected: Option<u64>) {
    assert_eq!(cut(&value), expected);
}

#[test]
fn reasons_are_opensearchs() {
    assert_eq!(reason("x", Refusal::NoNumber), "For input string: \"x\"");
    assert_eq!(
        reason("-1", Refusal::OutOfRange),
        "Value [-1] is out of range for an unsigned long"
    );
}
