use rstest::rstest;
use serde_json::{Value, json};

use super::Schedule;
use crate::json_tree;

const NOW: i64 = 1_797_413_000_000;

fn read(schedule: &Value) -> Schedule {
    Schedule::read(&json_tree::parse(&schedule.to_string()).unwrap(), NOW).unwrap()
}

fn every(period: i64, unit: &str, start: i64) -> Schedule {
    read(&json!({"interval": {"period": period, "unit": unit, "start_time": start}}))
}

#[rstest]
#[case::before_the_start(1, "Hours", 99, 100)]
#[case::at_the_start(1, "Hours", 100, 3_600_100)]
#[case::between(2, "Minutes", 120_099, 120_100)]
#[case::strictly_after(2, "Minutes", 120_100, 240_100)]
#[case::seconds(1, "Seconds", 100, 1100)]
#[case::days(1, "Days", 100, 86_400_100)]
#[case::never(i64::from(i32::MAX), "Days", i64::MAX, i64::MAX)]
fn an_interval_counts_from_its_start(
    #[case] period: i64,
    #[case] unit: &str,
    #[case] now: i64,
    #[case] next: i64,
) {
    assert_eq!(every(period, unit, 100).next_after(now), next);
}

#[test]
fn a_delay_comes_on_top() {
    let mut schedule = every(1, "Hours", 100);
    schedule.delayed(Some(50));
    assert_eq!(schedule.next_after(100), 150);
    assert_eq!(schedule.next_after(150), 3_600_150);
    assert_eq!(schedule.render()["interval"]["schedule_delay"], 50);
}

/// 01:00 in Helsinki is 23:00 UTC in winter, here with half an hour of delay.
#[test]
fn a_cron_expression_names_its_times() {
    let mut cron = json!({"expression": "0 1 * * *", "timezone": "Europe/Helsinki"});
    let mut schedule = read(&json!({"cron": cron}));
    let day = 1_797_379_200_000 / 86_400_000 * 86_400_000;
    assert_eq!(schedule.next_after(day), day + 23 * 3_600_000);
    schedule.delayed(Some(1_800_000));
    assert_eq!(schedule.next_after(day), day + 23 * 3_600_000 + 1_800_000);
    cron["schedule_delay"] = json!(1_800_000);
    assert_eq!(schedule.render(), json!({ "cron": cron }));
}

#[test]
fn a_time_that_never_comes_is_the_end_of_time() {
    let never = json!({"cron": {"expression": "0 0 31 2 *", "timezone": "UTC"}});
    assert_eq!(read(&never).next_after(NOW), i64::MAX);
}

/// OpenSearch keeps a delay of 0 once a job is no longer continuous.
#[test]
fn a_job_without_delay_keeps_its_schedule() {
    let mut schedule = every(1, "Hours", 100);
    schedule.delayed(None);
    assert_eq!(schedule, every(1, "Hours", 100));
    schedule.delayed(Some(5));
    schedule.delayed(None);
    let Schedule::Interval { delay, .. } = schedule else {
        panic!("not an interval")
    };
    assert_eq!(delay, Some(0));
}

/// Releases before 25 took this unit.
#[test]
fn milliseconds_of_an_older_job_go_on() {
    let kept = json!({"start_time": 100, "period": 500, "unit": "Millis"});
    let schedule: Schedule = serde_json::from_value(kept).unwrap();
    assert_eq!(schedule.next_after(100), 600);
}
