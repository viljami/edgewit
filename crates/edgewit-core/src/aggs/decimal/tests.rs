use rstest::rstest;

use super::Decimal;

/// What Java 21's `new DecimalFormat(pattern).format(value)` gives.
#[rstest]
#[case::two_places("0.00", 25.0, "25.00")]
#[case::half_to_even_down("0", 2.5, "2")]
#[case::half_to_even_up("0", 3.5, "4")]
#[case::the_exact_value_decides("0.0", 0.15, "0.1")]
#[case::groups("#,##0.00", 1_234_567.891, "1,234,567.89")]
#[case::no_group_to_part("#,##0", 999.0, "999")]
#[case::optional_places("0.0##", 1.25, "1.25")]
#[case::least_places("0.0##", 1.0, "1.0")]
#[case::least_digits("000", 7.0, "007")]
#[case::hash_shows_a_digit_before_its_point("#.##", 0.25, "0.25")]
#[case::zeros_after_a_hash_do_not("#.00", 0.25, ".25")]
#[case::hash_shows_zero("#", 0.0, "0")]
#[case::point_first(".##", 0.25, ".25")]
#[case::percent("#,##0.0%", 260.0, "26,000.0%")]
#[case::per_mille("0‰", 0.5, "500‰")]
#[case::affixes("$#,###.## 'x'", 260.0, "$260 x")]
#[case::quoted_special("'#'0", 5.0, "#5")]
#[case::doubled_quote("0 ''m", 5.0, "5 'm")]
#[case::negative("0.0", -3.25, "-3.2")]
#[case::negative_prefix("$0", -3.0, "-$3")]
#[case::negative_pattern("0;(0)", -3.0, "(3)")]
#[case::negative_pattern_of_a_positive("0;(0)", 3.0, "3")]
#[case::exponent("0.##E0", 260.0, "2.6E2")]
#[case::small_exponent("0.0E00", 0.001_25, "1.3E-03")]
#[case::zero_exponent("0.0E0", 0.0, "0.0E0")]
#[case::two_digits_before_the_point("00.0E0", 12345.0, "12.3E3")]
#[case::a_point_that_always_shows("0.", 3.0, "3.")]
#[case::groups_of_one("0,0", 123.0, "1,2,3")]
#[case::text_alone("abc", 3.5, "abc4")]
#[case::sign_of_a_rounded_zero("0.0", -0.01, "-0.0")]
#[case::the_double_not_the_decimal("0.00", 1.005, "1.00")]
#[case::not_a_number("0.0", f64::NAN, "NaN")]
#[case::infinite("0.0x", f64::INFINITY, "∞x")]
fn shows_a_number_as_java_does(#[case] pattern: &str, #[case] value: f64, #[case] shown: &str) {
    assert_eq!(Decimal::parse(pattern).unwrap().show(value), shown);
}

#[rstest]
#[case::two_points("0.0.0", "Multiple decimal separators in pattern \"0.0.0\"")]
#[case::zero_after_hash("0#0", "Unexpected '0' in pattern \"0#0\"")]
#[case::digits_after_the_suffix("0x0", "Unquoted special character '0' in pattern \"0x0\"")]
#[case::comma_last("#,", "Malformed pattern \"#,\"")]
#[case::open_quote("'a", "Malformed pattern \"'a\"")]
#[case::empty_exponent("0E", "Malformed exponential pattern \"0E\"")]
fn a_malformed_pattern_is_refused(#[case] pattern: &str, #[case] reason: &str) {
    assert_eq!(Decimal::parse(pattern).unwrap_err().reason, reason);
}

#[test]
fn patterns_without_a_like_are_refused_as_unsupported() {
    for pattern in ["##0.0E0", ""] {
        let err = Decimal::parse(pattern).unwrap_err();
        assert!(err.reason.contains("not supported by Edgewit"), "{pattern}");
    }
}
