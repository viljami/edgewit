use rstest::rstest;

use super::Decimal;

/// What Java 21's `new DecimalFormat(pattern).format(value)` gives.
#[rstest]
#[case::plain("0.0", "12.5", Some(12.5))]
#[case::groups("#,##0.0", "1,000.5", Some(1000.5))]
#[case::a_comma_without_groups("0", "1,000", Some(1.0))]
#[case::only_the_start("0", "100x", Some(100.0))]
#[case::exponent("0", "1E2", Some(100.0))]
#[case::negative_exponent("0", "15E-1x", Some(1.5))]
#[case::no_exponent("0", "1Ex", Some(1.0))]
#[case::negative("0", "-50", Some(-50.0))]
#[case::percent("0%", "50%", Some(0.5))]
#[case::no_percent_sign("0%", "50", None)]
#[case::text_before("'a'0", "a5", Some(5.0))]
#[case::negative_after_text("'a'0", "-a5", Some(-5.0))]
#[case::negative_form("0;(0)", "(5)", Some(-5.0))]
#[case::word("0", "many", None)]
#[case::point("0", ".", None)]
#[case::two_points("0", "1.5.2", Some(1.5))]
fn reads_what_a_pattern_starts_with(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] expected: Option<f64>,
) {
    assert_eq!(Decimal::parse(pattern).unwrap().read(text), expected);
}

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
#[case::a_tie_of_a_whole_number_goes_up("0E0", 25.0, "3E1")]
#[case::a_tie_of_a_fraction_goes_to_even("0E0", 2.5, "2E0")]
#[case::a_tie_past_a_long_goes_to_even("0E0", 2.5e21, "2E21")]
#[case::a_whole_number_below_a_tie("0E0", 24.0, "2E1")]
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

/// Exponents and the empty pattern over several magnitudes, one line per pattern, as Java 21 writes them.
#[rstest]
#[case::empty(
    "",
    "0 -0 1 1.5 12 123 1,234.5678 12,345 94,047 257.66301369863015 .5 .00012345 .0000000001 1,000,000,000,000,000,000,000 999.96 99,999.99 -1,234.5"
)]
#[case::multiples_of_three(
    "##0.0E0",
    "0.0E0 -0.0E0 1.0E0 1.5E0 12E0 123E0 1.235E3 12.35E3 94.05E3 257.7E0 500E-3 123.4E-6 100E-12 1.0E21 1.0E3 100E3 -1.234E3"
)]
#[case::optional_places(
    "##0.###E0",
    "0E0 -0E0 1E0 1.5E0 12E0 123E0 1.23457E3 12.345E3 94.047E3 257.663E0 500E-3 123.45E-6 100E-12 1E21 999.96E0 100E3 -1.2345E3"
)]
#[case::multiples_of_two(
    "#0.0E00",
    "0.0E00 -0.0E00 1.0E00 1.5E00 12E00 1.23E02 12.3E02 1.23E04 9.4E04 2.58E02 50E-02 1.23E-04 1.0E-10 10E20 10E02 10E04 -12.3E02"
)]
#[case::no_digit_before_the_point(
    "#E0",
    "E0 -E0 .1E1 .2E1 .1E2 .1E3 .1E4 .1E5 .9E5 .3E3 .5E0 .1E-3 .1E-9 .1E22 .1E4 .1E6 -.1E4"
)]
#[case::two_optional_digits(
    "##E0",
    "0E0 -0E0 1E0 1.5E0 12E0 1.2E2 12E2 1.2E4 9.4E4 2.6E2 50E-2 1.2E-4 1E-10 10E20 10E2 10E4 -12E2"
)]
#[case::hash_and_point(
    "#.##E0",
    "0E0 -0E0 1E0 1.5E0 1.2E1 1.23E2 1.23E3 1.23E4 9.4E4 2.58E2 5E-1 1.23E-4 1E-10 1E21 1E3 1E5 -1.23E3"
)]
#[case::three_digits(
    "000E0",
    "000E0 -000E0 100E-2 150E-2 120E-1 123E0 123E1 123E2 940E2 258E0 500E-3 123E-6 100E-12 100E19 100E1 100E3 -123E1"
)]
#[case::multiples_of_four(
    "###0.#E0",
    "0E0 -0E0 1E0 1.5E0 12E0 123E0 1234.6E0 1.2345E4 9.4047E4 257.66E0 5000E-4 1.2345E-4 100E-12 10E20 999.96E0 10E4 -1234.5E0"
)]
#[case::groups_do_not_count(
    "#,##0.0E0",
    "0.0E0 -0.0E0 1.0E0 1.5E0 12E0 123E0 1234.6E0 1.2345E4 9.4047E4 257.66E0 5000E-4 1.2345E-4 100E-12 10E20 999.96E0 10E4 -1234.5E0"
)]
#[case::a_point_that_always_shows(
    "##0.E0",
    "0.E0 -0.E0 1.E0 1.5E0 12.E0 123.E0 1.23E3 12.3E3 94.E3 258.E0 500.E-3 123.E-6 100.E-12 1.E21 1.E3 100.E3 -1.23E3"
)]
#[case::four_digits(
    "0000.00E0",
    "0000.00E0 -0000.00E0 1000.00E-3 1500.00E-3 1200.00E-2 1230.00E-1 1234.57E0 1234.50E1 9404.70E1 2576.63E-1 5000.00E-4 1234.50E-7 1000.00E-13 1000.00E18 9999.60E-1 1000.00E2 -1234.50E0"
)]
#[case::percent(
    "%##0.0E0",
    "%0.0E0 -%0.0E0 %100E0 %150E0 %1.2E3 %12.3E3 %123.5E3 %1.235E6 %9.405E6 %25.77E3 %50E0 %12.34E-3 %10E-9 %100E21 %100E3 %10E6 -%123.5E3"
)]
fn shows_exponents_as_java_does(#[case] pattern: &str, #[case] shown: &str) {
    let values = [
        0.0,
        -0.0,
        1.0,
        1.5,
        12.0,
        123.0,
        1234.5678,
        12345.0,
        94047.0,
        257.663_013_698_630_15,
        0.5,
        0.000_123_45,
        1e-10,
        1e21,
        999.96,
        99999.99,
        -1234.5,
    ];
    let format = Decimal::parse(pattern).unwrap();
    assert_eq!(values.map(|value| format.show(value)).join(" "), shown);
}

#[rstest]
#[case::every_digit("0", 9_007_199_254_740_993, "9007199254740993")]
#[case::groups_and_zeros("#,##0.0#", -9_007_199_254_740_993, "-9,007,199,254,740,993.0")]
#[case::percent("0%", 9_007_199_254_740_993, "900719925474099300%")]
#[case::beyond_a_long("0%", i64::MAX, "922337203685477580700%")]
#[case::least("0", i64::MIN, "-9223372036854775808")]
#[case::negative_in_brackets("0;(0)", -5, "(5)")]
#[case::empty("", 1_234_567, "1,234,567")]
#[case::zero("#.##", 0, "0")]
#[case::exponent("0.0E0", 1234, "1.2E3")]
fn shows_whole_numbers(#[case] pattern: &str, #[case] value: i64, #[case] shown: &str) {
    assert_eq!(Decimal::parse(pattern).unwrap().show_whole(value), shown);
}

/// As Java 25 writes them: fewer digits the wider the step between two doubles is.
#[rstest]
#[case::every_number(9_007_199_254_740_991.0, "9007199254740991.0")]
#[case::no_longer_every(9_007_199_254_740_992.0, "9007199254740992.0")]
#[case::all_digits(180_143_985_094_820_064.0, "180143985094820064.0")]
#[case::one_less(288_230_376_151_711_744.0, "288230376151711740.0")]
#[case::one_less_rounded_up(1_152_921_504_606_846_976.0, "1152921504606846980.0")]
#[case::two_less(2_305_843_009_213_693_952.0, "2305843009213694000.0")]
#[case::two_less_rounded_down(4_611_686_018_427_387_904.0, "4611686018427387900.0")]
#[case::the_last_of_a_long(9_223_372_036_854_774_784.0, "9223372036854774800.0")]
#[case::past_a_long(9_223_372_036_854_775_808.0, "9223372036854776000.0")]
#[case::unsigned(18_446_744_073_709_551_616.0, "18446744073709552000.0")]
fn very_large_numbers_end_in_zeros(#[case] value: f64, #[case] shown: &str) {
    assert_eq!(Decimal::parse("0.0").unwrap().show(value), shown);
}
