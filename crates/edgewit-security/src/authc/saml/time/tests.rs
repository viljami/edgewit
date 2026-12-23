use rstest::rstest;

use super::*;

#[rstest]
#[case::the_start("1970-01-01T00:00:00Z", Some(0))]
#[case::a_day("2026-01-31T12:34:56Z", Some(1_769_862_896))]
#[case::a_leap_day("2024-02-29T23:59:59Z", Some(1_709_251_199))]
#[case::after_a_leap_day("2024-03-01T00:00:00Z", Some(1_709_251_200))]
#[case::a_century("2100-03-01T00:00:00Z", Some(4_107_542_400))]
#[case::a_fraction("2026-01-31T12:34:56.789Z", Some(1_769_862_896))]
#[case::no_zone(" 2026-01-31T12:34:56 ", Some(1_769_862_896))]
#[case::ahead("2026-01-31T14:04:56+01:30", Some(1_769_862_896))]
#[case::behind("2026-01-31T07:34:56-05:00", Some(1_769_862_896))]
#[case::midnight("2026-01-31T24:00:00Z", Some(1_769_904_000))]
#[case::a_leap_second("2016-12-31T23:59:60Z", Some(1_483_228_800))]
#[case::no_time("2026-01-31", None)]
#[case::month_0("2026-00-01T00:00:00Z", None)]
#[case::month_13("2026-13-01T00:00:00Z", None)]
#[case::day_0("2026-01-00T00:00:00Z", None)]
#[case::day_32("2026-01-32T00:00:00Z", None)]
#[case::hour_25("2026-01-01T25:00:00Z", None)]
#[case::minute_60("2026-01-01T00:60:00Z", None)]
#[case::second_61("2026-01-01T00:00:61Z", None)]
#[case::before("1969-12-31T00:00:00Z", None)]
#[case::far("10000-01-01T00:00:00Z", None)]
#[case::signs("2026-+1-01T00:00:00Z", None)]
#[case::parts("2026-01-01T00:00Z", None)]
#[case::offset("2026-01-01T00:00:00+1", None)]
fn times_are_read(#[case] text: &str, #[case] expected: Option<i64>) {
    assert_eq!(read(text), expected);
}

#[rstest]
#[case(0, "1970-01-01T00:00:00Z")]
#[case(1_709_251_199, "2024-02-29T23:59:59Z")]
#[case(1_735_689_599, "2024-12-31T23:59:59Z")]
#[case(1_735_689_600, "2025-01-01T00:00:00Z")]
#[case(1_769_862_896, "2026-01-31T12:34:56Z")]
#[case(4_107_542_399, "2100-02-28T23:59:59Z")]
fn times_are_written(#[case] seconds: i64, #[case] expected: &str) {
    assert_eq!(write(seconds), expected);
}
