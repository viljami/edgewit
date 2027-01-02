//! Java's number parsing, case by case as OpenSearch 3.10.1's `numeric_detection` classified each string.

use rstest::rstest;

use super::{decode, is_decimal, parse_double, parse_long, refusal};

#[rstest]
#[case::digits("5", Some(5))]
#[case::negative("-3", Some(-3))]
#[case::plus("+5", Some(5))]
#[case::leading_zeros("00012", Some(12))]
#[case::largest("9223372036854775807", Some(i64::MAX))]
#[case::too_large("9223372036854775808", None)]
#[case::space(" 5", None)]
#[case::fraction("5.5", None)]
#[case::suffix("5L", None)]
#[case::underscore("1_000", None)]
#[case::empty("", None)]
#[case::sign_only("-", None)]
fn longs(#[case] text: &str, #[case] long: Option<i64>) {
    assert_eq!(parse_long(text), long);
}

#[rstest]
#[case::fraction("5.5", Some(5.5))]
#[case::exponent("1e3", Some(1000.0))]
#[case::upper_exponent("1E-5", Some(1e-5))]
#[case::spaces(" 5", Some(5.0))]
#[case::trailing_space("5 ", Some(5.0))]
#[case::trailing_dot("5.", Some(5.0))]
#[case::leading_dot(".5", Some(0.5))]
#[case::double_suffix("5d", Some(5.0))]
#[case::float_suffix("5f", Some(5.0))]
#[case::huge("9999999999999999999999", Some(1e22))]
#[case::infinity("Infinity", Some(f64::INFINITY))]
#[case::rust_infinity("inf", None)]
#[case::hex("0x10", None)]
#[case::long_suffix("5L", None)]
#[case::underscore("1_000", None)]
#[case::comma("1,5", None)]
#[case::empty("", None)]
#[case::dot(".", None)]
#[case::bare_exponent("1e", None)]
fn doubles(#[case] text: &str, #[case] double: Option<f64>) {
    assert_eq!(parse_double(text), double);
}

#[test]
fn nan_is_a_double() {
    assert!(parse_double("NaN").is_some_and(f64::is_nan));
}

#[rstest]
#[case::letters("x", "For input string: \"x\"")]
#[case::two_points("10.0.0", "multiple points")]
#[case::signed(" -1..", "multiple points")]
#[case::letter_first("1.x.2", "For input string: \"1.x.2\"")]
#[case::blank(" ", "empty String")]
fn what_java_says_of_no_number(#[case] text: &str, #[case] reason: &str) {
    assert_eq!(refusal(text).reason, reason);
}

#[rstest]
#[case::whole("-3", true)]
#[case::exponent("1e3", true)]
#[case::trailing_point("3.", true)]
#[case::blank_before(" 3", false)]
#[case::blank_after("3 ", false)]
#[case::letter("3d", false)]
#[case::word("x3", false)]
#[case::infinite("Infinity", false)]
#[case::empty("", false)]
fn decimals(#[case] text: &str, #[case] is_one: bool) {
    assert_eq!(is_decimal(text), is_one);
}

#[rstest]
#[case("10", Some(10))]
#[case("-10", Some(-10))]
#[case("+10", Some(10))]
#[case("0x1F", Some(31))]
#[case("-#f", Some(-15))]
#[case("010", Some(8))]
#[case("0", Some(0))]
#[case("09", None)]
#[case("-2147483648", Some(i32::MIN))]
#[case("2147483648", None)]
#[case("--1", None)]
#[case("0x", None)]
#[case("", None)]
#[case(" 1", None)]
fn a_whole_number_is_read_as_integer_decode_does(#[case] text: &str, #[case] read: Option<i32>) {
    assert_eq!(decode(text), read);
}
