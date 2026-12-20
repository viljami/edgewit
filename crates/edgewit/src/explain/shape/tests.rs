use rstest::rstest;

use super::{duration, time};

#[rstest]
#[case::millis(250, "250ms")]
#[case::seconds(45_300, "45.3s")]
#[case::whole_minute(60_000, "1m")]
#[case::hours(5_400_000, "1.5h")]
fn durations_print_as_time_values(#[case] ms: u64, #[case] shown: &str) {
    assert_eq!(duration(ms), shown);
}

#[test]
fn times_are_iso_8601_in_utc() {
    assert_eq!(time(1_766_224_800_000), "2025-12-20T10:00:00.000Z");
}
