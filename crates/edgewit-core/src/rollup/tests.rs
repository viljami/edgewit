//! Rollup job bodies: what OpenSearch's index-management plugin accepts and refuses, with its messages, and what
//! Edgewit refuses beyond it (ADR 0393).

use rstest::rstest;
use serde_json::{Value, json};

use super::Job;
use crate::error::{ErrorKind, IndexError, told};

const NOW: i64 = 1_797_413_000_000;
/// Bodies with OpenSearch 3.10.1's answers, which the compat tests ask it again: the error, or the job. After the first
/// one, a job is what differs from that.
const LIST: &str = include_str!("bodies.json");

/// The job of `body` as the list has it: with a `T` for the times that OpenSearch sets.
fn shown(body: &str) -> Value {
    let job = match Job::parse("rpj", body.as_bytes(), NOW) {
        Ok(job) => job,
        Err(error) => return told::listed(&error),
    };
    let mut shown = job.render(None);
    for path in [
        "/last_updated_time",
        "/enabled_time",
        "/schedule/interval/start_time",
    ] {
        if let Some(time) = shown.pointer_mut(path)
            && time.as_i64() == Some(NOW)
        {
            *time = json!("T");
        }
    }
    shown
}

#[test]
fn a_job_is_read_as_listed() {
    let list: Vec<(String, Value)> = serde_json::from_str(LIST).unwrap();
    let plain = &list[0].1;
    let mut others = Vec::new();
    for (at, (body, expected)) in list.iter().enumerate() {
        let mut found = shown(body);
        if at > 0 && found.get("rollup_id").is_some() {
            let shown = found.as_object_mut().unwrap();
            shown.retain(|name, value| *value != plain[name]);
        }
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// Reads a job with the fields `changes`, given as JSON texts.
fn parse(changes: &Value) -> Result<Job, IndexError> {
    let list: Vec<(String, Value)> = serde_json::from_str(LIST).unwrap();
    let mut body: Value = serde_json::from_str(&list[0].0).unwrap();
    for (name, text) in changes.as_object().unwrap() {
        body["rollup"][name] = serde_json::from_str(text.as_str().unwrap()).unwrap();
    }
    Job::parse("r1", body.to_string().as_bytes(), NOW)
}

/// OpenSearch 3.10.1 answers the first five with a 500, and takes the metric `cardinality`.
#[rstest]
#[case::no_expression("schedule", r#"{"cron":{}}"#, "Expression must not be null")]
#[case::no_zone(
    "schedule",
    r#"{"cron":{"expression":"0 1 * * *"}}"#,
    "A cron schedule needs a timezone"
)]
#[case::zone(
    "schedule",
    r#"{"cron":{"expression":"0 1 * * *","timezone":"Nope"}}"#,
    "Unknown time-zone ID: Nope"
)]
#[case::late_without_start(
    "schedule",
    r#"{"interval":{"period":1,"unit":"Hours","schedule_delay":7}}"#,
    "A schedule_delay needs a start_time"
)]
#[case::zone_of_dates(
    "dimensions",
    r#"[{"date_histogram":{"source_field":"ts","fixed_interval":"1h","timezone":"nope"}}]"#,
    "Unknown time-zone ID: nope"
)]
#[case::endless("dimensions", r#"[{"date_histogram":{"source_field":"ts","fixed_interval":"1h"}},{"histogram":{"source_field":"n","interval":"Infinity"}}]"#, "Interval must be a positive decimal")]
fn what_edgewit_refuses_in_its_own_way(
    #[case] field: &str,
    #[case] text: &str,
    #[case] reason: &str,
) {
    let error = parse(&json!({ field: text })).unwrap_err();
    assert_eq!(
        (error.kind, error.reason.as_str()),
        (ErrorKind::IllegalArgumentException, reason)
    );
}

#[test]
fn a_body_that_is_no_json_says_where() {
    let refused = |body: &[u8]| told::told(&Job::parse("r1", body, NOW).unwrap_err());
    assert_eq!(
        refused(b"{\"rollup\":"),
        "json_parse_exception unexpected end of input at [1:11]"
    );
    assert!(refused(b"\xff").starts_with("json_parse_exception invalid utf-8"));
}

/// The first release that reads such a job.
#[rstest]
#[case::plain(json!({}), None)]
#[case::cron(json!({"schedule": r#"{"cron":{"expression":"0 1 * * *","timezone":"UTC"}}"#}), Some((25, 0)))]
#[case::late(json!({"schedule": r#"{"interval":{"period":1,"unit":"Days","start_time":1,"schedule_delay":7}}"#}), Some((25, 0)))]
#[case::settings(json!({"target_index_settings": "{}"}), Some((25, 0)))]
#[case::routed(json!({"routing_field": r#""k""#, "dimensions": r#"[{"date_histogram":{"source_field":"ts","fixed_interval":"1h"}},{"terms":{"source_field":"k"}}]"#}), Some((25, 0)))]
#[case::months(json!({"dimensions": r#"[{"date_histogram":{"source_field":"ts","calendar_interval":"1M"}}]"#}), Some((25, 0)))]
#[case::distinct(json!({"metrics": r#"[{"source_field":"n","metrics":[{"max":{}}]},{"source_field":"k","metrics":[{"cardinality":{}}]}]"#}), Some((25, 1)))]
fn new_jobs_need_new_nodes(#[case] changes: Value, #[case] since: Option<(u64, u64)>) {
    assert_eq!(parse(&changes).unwrap().since(), since);
}

/// As release 24 kept it.
#[test]
fn a_job_from_before_is_still_read() {
    let kept = json!({
        "id": "r1", "enabled": true,
        "schedule": {"start_time": 5, "period": 2, "unit": "Hours"},
        "last_updated_time": 7, "enabled_time": 7, "description": "d", "source_index": "a", "target_index": "b",
        "page_size": 10, "delay": null, "continuous": false,
        "dimensions": [
            {"date_histogram": {"source_field": "t", "interval_kind": "fixed_interval", "interval": "1h", "interval_ms": 3_600_000}},
            {"terms": {"source_field": "s"}}
        ],
        "metrics": [{"source_field": "v", "metrics": ["min", "value_count"]}]
    });
    let job: Job = serde_json::from_value(kept.clone()).unwrap();
    assert_eq!(job.since(), None);
    assert_eq!(job.schedule.next_after(5), 7_200_005);
    assert_eq!(
        serde_json::to_value(&job).unwrap(),
        kept,
        "and written for it"
    );
}

#[test]
fn what_a_new_version_changes_is_named() {
    let job = parse(
        &json!({"delay": "5", "metrics": r#"[{"source_field":"n","metrics":[{"min":{}}]}]"#}),
    )
    .unwrap();
    let mut other = job.clone();
    (other.page_size, other.delay, other.description) = (5, Some(6), "other".to_owned());
    assert!(job.changed(&other).is_empty(), "those may change");
    other.continuous = true;
    other.dimensions.clear();
    other.metrics.clear();
    other.source_index.push('2');
    other.target_index.push('2');
    other.routing_field = Some("k".to_owned());
    let all = [
        "continuous",
        "dimensions",
        "metrics",
        "source_index",
        "target_index",
        "routing_field",
    ];
    assert_eq!(job.changed(&other), all);
}

/// A delay reaches back to 1970 at most.
#[test]
fn a_delay_is_no_longer_than_the_time_until_now() {
    let latest = |delay: i64| parse(&json!({"delay": delay.to_string()}));
    assert_eq!(latest(NOW).unwrap().delay, Some(NOW));
    let why = "Delay must be less than the current unix time";
    assert_eq!(latest(NOW + 1).unwrap_err().reason, why);
}
