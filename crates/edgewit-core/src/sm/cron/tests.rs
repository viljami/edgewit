use jiff::tz::TimeZone;
use rstest::rstest;

use super::*;

fn at(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

fn next(expression: &str, after: &str, zone: &str) -> Option<String> {
    let zone = TimeZone::get(zone).unwrap();
    Cron::parse(expression)
        .unwrap()
        .next_after(at(after), &zone)
        .map(|ms| jiff::Timestamp::from_millisecond(ms).unwrap().to_string())
}

#[rstest]
#[case::every_minute("* * * * *", "2026-01-01T00:00:30Z", "2026-01-01T00:01:00Z")]
#[case::strictly_after("0 8 * * *", "2026-01-01T08:00:00Z", "2026-01-02T08:00:00Z")]
#[case::daily("0 8 * * *", "2026-01-01T09:00:00Z", "2026-01-02T08:00:00Z")]
#[case::steps("*/15 * * * *", "2026-01-01T00:16:00Z", "2026-01-01T00:30:00Z")]
#[case::range_step("10-40/10 * * * *", "2026-01-01T00:41:00Z", "2026-01-01T01:10:00Z")]
#[case::list("0 6,18 * * *", "2026-01-01T07:00:00Z", "2026-01-01T18:00:00Z")]
#[case::weekday_name("0 0 * * MON", "2026-01-01T00:00:00Z", "2026-01-05T00:00:00Z")]
#[case::sunday_as_seven("0 0 * * 7", "2026-01-01T00:00:00Z", "2026-01-04T00:00:00Z")]
#[case::month_name("0 0 1 mar *", "2026-01-01T00:00:00Z", "2026-03-01T00:00:00Z")]
#[case::leap_day("0 0 29 2 *", "2026-01-01T00:00:00Z", "2028-02-29T00:00:00Z")]
#[case::either_day("0 0 13 * FRI", "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z")]
fn the_next_run_in_utc(#[case] expression: &str, #[case] after: &str, #[case] expected: &str) {
    assert_eq!(next(expression, after, "UTC").as_deref(), Some(expected));
}

#[test]
fn the_time_zone_decides_the_hour() {
    // 08:00 in Los Angeles is 16:00 UTC in winter and 15:00 UTC in summer.
    assert_eq!(
        next("0 8 * * *", "2026-01-01T00:00:00Z", "America/Los_Angeles").as_deref(),
        Some("2026-01-01T16:00:00Z")
    );
    assert_eq!(
        next("0 8 * * *", "2026-07-01T00:00:00Z", "America/Los_Angeles").as_deref(),
        Some("2026-07-01T15:00:00Z")
    );
}

#[test]
fn an_impossible_date_never_runs() {
    assert_eq!(next("0 0 30 2 *", "2026-01-01T00:00:00Z", "UTC"), None);
}

#[rstest]
#[case::too_few(
    "0 8 * *",
    "Invalid cron expression [0 8 * *]: expected 5 fields, found 4"
)]
#[case::out_of_range(
    "60 * * * *",
    "Invalid cron expression [60 * * * *]: [60] is not within 0-59"
)]
#[case::bad_name(
    "0 0 * * FUN",
    "Invalid cron expression [0 0 * * FUN]: invalid value [FUN]"
)]
#[case::bad_step(
    "*/0 * * * *",
    "Invalid cron expression [*/0 * * * *]: invalid step [0]"
)]
fn a_malformed_expression_is_refused(#[case] expression: &str, #[case] reason: &str) {
    assert_eq!(Cron::parse(expression).unwrap_err(), reason);
}
