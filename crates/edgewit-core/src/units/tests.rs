use rstest::rstest;

use super::{bytes, bytes_text, time_ms};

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
#[case::rounded_up_to_whole(2047, "2kb")]
#[case::no_limit(u64::MAX, "16384pb")]
fn sizes_as_text(#[case] bytes: u64, #[case] expected: &str) {
    assert_eq!(bytes_text(bytes), expected);
}
