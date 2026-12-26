use rstest::rstest;

use super::{bytes, bytes_text, given_ms, time_ms, time_text};

#[rstest]
#[case::days("30d", Some(2_592_000_000))]
#[case::hours("1h", Some(3_600_000))]
#[case::minutes("5m", Some(300_000))]
#[case::millis("100ms", Some(100))]
#[case::upper_case("2S", Some(2000))]
#[case::no_unit("10", None)]
#[case::unknown_unit("3w", None)]
#[case::empty("", None)]
fn time_values(#[case] text: &str, #[case] expected: Option<u64>) {
    assert_eq!(time_ms(text), expected);
}

#[rstest]
#[case::a_minute("1m", Some(60_000))]
#[case::a_month("1M", None)]
#[case::a_month_and_a_space("1M ", None)]
#[case::milliseconds("1Ms", Some(1))]
#[case::a_day("1D", Some(86_400_000))]
#[case::a_word("x", None)]
fn times_of_a_request(#[case] text: &str, #[case] expected: Option<u64>) {
    assert_eq!(given_ms(text), expected);
}

#[rstest]
#[case::gigabytes("1gb", Some(1_073_741_824))]
#[case::bytes("10b", Some(10))]
#[case::kilobytes("2kb", Some(2048))]
#[case::no_unit("10", None)]
fn byte_sizes(#[case] text: &str, #[case] expected: Option<u64>) {
    assert_eq!(bytes(text), expected);
}

#[rstest]
#[case::below_a_kilobyte(1023, "1023b")]
#[case::whole(12 << 20, "12mb")]
#[case::a_tenth(4608, "4.5kb")]
#[case::never_rounded_up(2047, "1.9kb")]
#[case::no_limit(u64::MAX, "16383.9pb")]
fn sizes_as_text(#[case] bytes: u64, #[case] expected: &str) {
    assert_eq!(bytes_text(bytes), expected);
}

/// Each as `POST _plugins/_ism/simulate` of OpenSearch 3.10.1 shows it.
#[rstest]
#[case::nothing(0, "0ms")]
#[case::a_part_of_a_second(999, "999ms")]
#[case::a_second(1000, "1s")]
#[case::never_rounded_up(1999, "1.9s")]
#[case::almost_a_minute(59_999, "59.9s")]
#[case::without_a_tenth(61_000, "1m")]
#[case::minutes(6_000_000, "1.6h")]
#[case::hours(36 * 3_600_000, "1.5d")]
#[case::days(99 * 86_400_000, "99d")]
fn times_as_text(#[case] ms: i64, #[case] expected: &str) {
    assert_eq!(time_text(ms), expected);
}
