use rstest::rstest;
use serde_json::{Value, json};

use super::Schedule;

/// 2026-01-01T00:00:00Z.
const NEW_YEAR: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;

fn parsed(value: &Value) -> Schedule {
    Schedule::parse(value, NEW_YEAR).unwrap()
}

#[rstest]
#[case("Minutes", MINUTE)]
#[case("SECONDS", 1000)]
#[case("hours", 60 * MINUTE)]
#[case("Days", 24 * 60 * MINUTE)]
fn an_interval_counts_from_its_start(#[case] unit: &str, #[case] millis: i64) {
    let schedule =
        parsed(&json!({"interval": {"start_time": NEW_YEAR, "period": 2, "unit": unit}}));
    assert_eq!(schedule.next(NEW_YEAR - 1), Some(NEW_YEAR));
    assert_eq!(schedule.next(NEW_YEAR), Some(NEW_YEAR + 2 * millis));
    assert_eq!(
        schedule.next(NEW_YEAR + 2 * millis - 1),
        Some(NEW_YEAR + 2 * millis)
    );
    assert_eq!(
        schedule.next(NEW_YEAR + 5 * millis),
        Some(NEW_YEAR + 6 * millis)
    );
}

#[test]
fn an_interval_without_a_start_counts_from_now() {
    let schedule = parsed(&json!({"interval": {"period": 1, "unit": "Minutes"}}));
    let shown = json!({"interval": {"start_time": NEW_YEAR, "period": 1, "unit": "Minutes"}});
    assert_eq!(schedule.render(), shown);
}

#[test]
fn an_interval_beyond_all_time_never_comes() {
    let schedule = parsed(&json!({"interval": {"period": i64::MAX, "unit": "Days"}}));
    assert_eq!(schedule.next(NEW_YEAR), None);
}

#[test]
fn a_cron_expression_is_read_in_its_time_zone() {
    let value = json!({"cron": {"expression": "0 6 * * *", "timezone": "Europe/Helsinki"}});
    let schedule = parsed(&value);
    assert_eq!(schedule.next(NEW_YEAR), Some(NEW_YEAR + 4 * 60 * MINUTE));
    assert_eq!(schedule.render(), value);
}

/// Checked on OpenSearch 3.10.1, but for the time zone, which it answers with a 500.
#[rstest]
#[case(json!({}), "Invalid schedule document object.")]
#[case(json!("daily"), "Invalid schedule document object.")]
#[case(json!({"foo": {}}), "Unknown schedule type foo")]
#[case(
    json!({"interval": {"period": 0, "unit": "Minutes"}}),
    "Transform job schedule interval must be greater than 0"
)]
#[case(json!({"interval": {"unit": "Minutes"}}), "Transform job schedule interval must be greater than 0")]
#[case(
    json!({"interval": {"period": 1}}),
    "Interval unit null is not supported, expects [Days, Minutes, Seconds, Hours]"
)]
#[case(
    json!({"interval": {"period": 1, "unit": "Fort"}}),
    "No enum constant java.time.temporal.ChronoUnit.FORT"
)]
#[case(json!({"interval": {"period": 1, "unit": "Minutes", "foo": 1}}), "Unknown interval field foo")]
#[case(
    json!({"cron": {"expression": "x", "timezone": "UTC"}}),
    "Cron expression contains 1 parts but we expect one of [5]"
)]
#[case(json!({"cron": {"expression": "* * * * *", "timezone": "Nope"}}), "Unknown time-zone ID: Nope")]
fn a_schedule_that_cannot_be_used_is_refused(#[case] value: Value, #[case] reason: &str) {
    let refusal = Schedule::parse(&value, NEW_YEAR).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}
