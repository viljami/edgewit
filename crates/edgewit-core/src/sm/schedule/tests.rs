use serde_json::json;

use super::*;

#[test]
fn an_interval_runs_every_period_from_its_start() {
    let schedule = Schedule::parse(
        &json!({"interval": {"start_time": 1_000, "period": 2, "unit": "Minutes"}}),
    )
    .unwrap();
    assert_eq!(schedule.next_after(0), Some(1_000));
    assert_eq!(schedule.next_after(1_000), Some(121_000));
    assert_eq!(schedule.next_after(121_001), Some(241_000));
}

#[test]
fn a_cron_schedule_defaults_to_utc() {
    let schedule = Schedule::parse(&json!({"cron": {"expression": "0 * * * *"}})).unwrap();
    assert_eq!(schedule.next_after(1), Some(3_600_000));
}

#[test]
fn a_malformed_schedule_is_refused() {
    let reason = |value| Schedule::parse(&value).unwrap_err().reason;
    assert_eq!(
        reason(json!({"cron": {"expression": "0 8 * * *", "timezone": "Mars/Base"}})),
        "Unknown time-zone ID: Mars/Base"
    );
    assert_eq!(
        reason(json!({"cron": {"expression": "0 8 *"}})),
        "Invalid cron expression [0 8 *]: expected 5 fields, found 3"
    );
    assert_eq!(
        reason(json!({"interval": {"period": 1, "unit": "Weeks"}})),
        "Unsupported interval unit [Weeks]: use Minutes, Hours or Days"
    );
    assert_eq!(
        reason(json!({"daily": true})),
        "Invalid schedule: expected a cron or an interval schedule"
    );
}
