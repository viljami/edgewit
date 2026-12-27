use rstest::rstest;

use super::check_window;

#[rstest]
#[case::least("1m")]
#[case::five("5m")]
#[case::ten("10m")]
#[case::thirty("30m")]
#[case::in_seconds("60s")]
#[case::hour("1h")]
#[case::hour_and_a_second("3601s")]
#[case::three_hours("180m")]
#[case::most("1d")]
fn a_window_may_be(#[case] text: &str) {
    assert!(check_window("s", text).is_ok());
}

#[rstest]
#[case::short("30s", "failed to parse value [30s] for setting [s], must be >= [1m]")]
#[case::nothing("0", "failed to parse value [0] for setting [s], must be >= [1m]")]
#[case::never("-1", "failed to parse value [-1] for setting [s], must be >= [1m]")]
#[case::long("25h", "Window size setting should be between [1m, 1d], was (1d)")]
#[case::odd(
    "2m",
    "Window size should be a multiple of 1 hour, or one of [1m, 5m, 10m, 30m], was (2m)"
)]
#[case::odd_hours(
    "90m",
    "Window size should be a multiple of 1 hour, or one of [1m, 5m, 10m, 30m], was (1.5h)"
)]
#[case::no_time(
    "x",
    "failed to parse setting [s] with value [x] as a time value: unit is missing or unrecognized"
)]
fn a_window_cannot_be(#[case] text: &str, #[case] reason: &str) {
    let refused = check_window("s", text).expect_err("a refusal");
    assert_eq!(refused.body()["error"]["reason"], reason);
}
