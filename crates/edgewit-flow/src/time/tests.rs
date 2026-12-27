use rstest::rstest;

use super::*;

#[rstest]
#[case("5nanos", 5)]
#[case("3micros", 3_000)]
#[case("10ms", 10_000_000)]
#[case(" 2S ", 2_000_000_000)]
#[case("1m", 60_000_000_000)]
#[case("2 h", 7_200_000_000_000)]
#[case("1d", 86_400_000_000_000)]
#[case("0", 0)]
fn a_length_has_a_unit(#[case] text: &str, #[case] nanos: u64) {
    assert_eq!(parse(text, "a").unwrap(), Duration::from_nanos(nanos));
}

#[rstest]
#[case(
    "x",
    "failed to parse setting [a] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case(
    "5",
    "failed to parse setting [a] with value [5] as a time value: unit is missing or unrecognized"
)]
#[case("-5s", "failed to parse setting [a] with value [-5s] as a time value")]
#[case(
    "99999999999d",
    "failed to parse setting [a] with value [99999999999d] as a time value"
)]
fn anything_else_is_refused(#[case] text: &str, #[case] reason: &str) {
    assert_eq!(parse(text, "a").unwrap_err(), Refusal::bad(reason));
}
