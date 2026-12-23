use rstest::rstest;

use super::*;

fn at(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

fn cron(expression: &str, timezone: &str) -> Schedule {
    let schedule = json!({"cron": {"expression": expression, "timezone": timezone}});
    Schedule::parse(Some(&schedule)).unwrap()
}

#[rstest]
#[case::nothing(None, "Monitor schedule is null")]
#[case::null(Some(Value::Null), "Monitor schedule is null")]
#[case::empty(Some(json!({})), "Schedule is null.")]
#[case::both(
    Some(json!({"period": {"interval": 1, "unit": "DAYS"}, "cron": {}})),
    "You can only specify one type of schedule."
)]
#[case::zero(
    Some(json!({"period": {"interval": 0, "unit": "MINUTES"}})),
    "Interval is not allowed to be 0 or negative"
)]
#[case::unit(
    Some(json!({"period": {"interval": 1, "unit": "blink"}})),
    "No enum constant java.time.temporal.ChronoUnit.BLINK"
)]
#[case::parts(
    Some(json!({"cron": {"expression": "x", "timezone": "UTC"}})),
    "Cron expression contains 1 parts but we expect one of [5]"
)]
#[case::zone(
    Some(json!({"cron": {"expression": "* * * * *", "timezone": "x"}})),
    "Timezone x is not supported"
)]
#[case::no_zone(
    Some(json!({"cron": {"expression": "* * * * *"}})),
    "Timezone in cron schedule is null."
)]
#[case::no_expression(
    Some(json!({"cron": {"timezone": "UTC"}})),
    "Expression in cron schedule is null."
)]
fn a_schedule_that_cannot_be_used_is_refused(#[case] value: Option<Value>, #[case] reason: &str) {
    assert_eq!(Schedule::parse(value.as_ref()), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::period(json!({"period": {"interval": 5, "unit": "HOURS"}}))]
#[case::cron(json!({"cron": {"expression": "0 9 * * *", "timezone": "Europe/Helsinki"}}))]
fn a_schedule_is_shown_as_it_was_given(#[case] value: Value) {
    assert_eq!(Schedule::parse(Some(&value)).unwrap().render(), value);
}

#[rstest]
#[case::seconds(10, "SECONDS", 10_000)]
#[case::minutes(2, "minutes", 120_000)]
#[case::hours(1, "HOURS", 3_600_000)]
#[case::days(1, "DAYS", 86_400_000)]
fn a_period_counts_from_when_the_monitor_was_enabled(
    #[case] interval: i64,
    #[case] unit: &str,
    #[case] every: i64,
) {
    let schedule = json!({"period": {"interval": interval, "unit": unit}});
    let schedule = Schedule::parse(Some(&schedule)).unwrap();
    assert_eq!(schedule.next(700, 0), Some(700 + every));
    assert_eq!(schedule.next(700, 700 + every - 1), Some(700 + every));
    assert_eq!(schedule.next(700, 700 + every), Some(700 + 2 * every));
    assert_eq!(schedule.start_of(5 * every), 4 * every);
}

#[rstest]
#[case::every_minute("* * * * *", "2026-03-01T10:05:00Z", "2026-03-01T10:04:00Z")]
#[case::daily_in_its_zone("0 9 * * *", "2026-07-02T06:00:00Z", "2026-07-01T06:00:00Z")]
#[case::monthly("0 0 1 * *", "2026-02-28T22:00:00Z", "2026-01-31T22:00:00Z")]
#[case::yearly("0 0 1 1 *", "2026-12-31T22:00:00Z", "2025-12-31T22:00:00Z")]
fn a_cron_run_looks_at_the_time_since_the_run_before(
    #[case] expression: &str,
    #[case] end: &str,
    #[case] start: &str,
) {
    let schedule = cron(expression, "Europe/Helsinki");
    assert_eq!(schedule.start_of(at(end)), at(start));
    assert_eq!(schedule.next(0, at(start)), Some(at(end)));
}

#[test]
fn a_cron_expression_that_never_comes_has_no_run() {
    let schedule = cron("0 0 30 2 *", "UTC");
    assert_eq!(schedule.next(0, at("2026-01-01T00:00:00Z")), None);
    assert_eq!(schedule.start_of(1000), 1000);
}

#[test]
fn schedules_are_the_same_when_they_are_written_the_same() {
    assert_eq!(cron("0 9 * * *", "UTC"), cron("0 9 * * *", "UTC"));
    assert_ne!(cron("0 9 * * *", "UTC"), cron("0 8 * * *", "UTC"));
}
