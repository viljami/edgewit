//! Rollup job bodies: what OpenSearch's index-management plugin accepts and refuses, with its messages, and what
//! Edgewit refuses beyond it (ADR 0013).

use rstest::rstest;
use serde_json::{Value, json};

use super::{Dimension, Job, Metric};
use crate::error::ErrorKind;

const NOW: i64 = 1_797_413_000_000;

fn body(overrides: &Value) -> Value {
    let mut rollup = json!({
        "source_index": "src",
        "target_index": "src-rollup",
        "description": "d",
        "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 1_700_000_000}},
        "page_size": 1000,
        "delay": 0,
        "continuous": false,
        "dimensions": [
            {"date_histogram": {"source_field": "@timestamp", "fixed_interval": "1h", "timezone": "UTC"}},
            {"terms": {"source_field": "sensorMac"}}
        ],
        "metrics": [{"source_field": "temperature", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}]}]
    });
    for (key, value) in overrides.as_object().unwrap() {
        if value.is_null() {
            rollup.as_object_mut().unwrap().remove(key);
        } else {
            rollup[key] = value.clone();
        }
    }
    json!({ "rollup": rollup })
}

fn parse(overrides: &Value) -> Result<Job, crate::error::IndexError> {
    Job::parse("r1", body(overrides).to_string().as_bytes(), NOW)
}

#[test]
fn a_job_renders_as_opensearch_shows_it() {
    let job = parse(&json!({})).unwrap();
    assert_eq!(
        job.render(None),
        json!({
            "rollup_id": "r1", "enabled": true,
            "schedule": {"interval": {"start_time": 1_700_000_000, "period": 1, "unit": "Minutes", "schedule_delay": 0}},
            "last_updated_time": NOW, "enabled_time": NOW, "description": "d", "schema_version": 31,
            "source_index": "src", "target_index": "src-rollup", "metadata_id": null, "page_size": 1000,
            "delay": 0, "continuous": false,
            "dimensions": [
                {"date_histogram": {"fixed_interval": "1h", "source_field": "@timestamp", "target_field": "@timestamp", "timezone": "UTC", "format": null}},
                {"terms": {"source_field": "sensorMac", "target_field": "sensorMac"}}
            ],
            "metrics": [{"source_field": "temperature", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}]}]
        })
    );
    assert_eq!(job.date_histogram(), ("@timestamp", 3_600_000));
    assert_eq!(job.metrics[0].metrics[2], Metric::Avg);
}

#[test]
fn defaults_fill_what_the_body_leaves_out() {
    let job = parse(&json!({"delay": null, "continuous": null, "metrics": null,
        "schedule": {"interval": {"period": 2, "unit": "Hours"}}}))
    .unwrap();
    assert_eq!(job.delay, None);
    assert!(!job.continuous);
    assert!(job.metrics.is_empty());
    assert_eq!(job.schedule.start_time, NOW);
    assert_eq!(job.schedule.every_ms(), 7_200_000);
    let job = parse(&json!({"enabled": false})).unwrap();
    assert_eq!(job.enabled_time, None);
}

#[test]
fn calendar_weeks_and_histograms_are_dimensions_too() {
    let job = parse(&json!({"dimensions": [
        {"histogram": {"source_field": "humidity", "interval": 5}},
        {"date_histogram": {"source_field": "@timestamp", "calendar_interval": "1w"}}
    ]}))
    .unwrap();
    assert_eq!(job.date_histogram(), ("@timestamp", 604_800_000));
    assert!(matches!(job.dimensions[0], Dimension::Histogram { .. }));
}

#[rstest]
#[case::no_schedule(json!({"schedule": null}), "Rollup schedule is null")]
#[case::no_description(json!({"description": null}), "Rollup description is null")]
#[case::no_source(json!({"source_index": null}), "Rollup source index is null")]
#[case::no_target(json!({"target_index": null}), "Rollup target index is null")]
#[case::same_index(json!({"target_index": "src"}), "Your source and target index cannot be the same")]
#[case::no_page_size(json!({"page_size": null}), "Rollup page size is null")]
#[case::page_size_zero(json!({"page_size": 0}), "Page size must be between 1 and 10,000")]
#[case::page_size_big(json!({"page_size": 10_001}), "Page size must be between 1 and 10,000")]
#[case::no_date(json!({"dimensions": [{"terms": {"source_field": "sensorMac"}}]}), "Must specify precisely one date histogram dimension")]
#[case::no_interval(json!({"dimensions": [{"date_histogram": {"source_field": "@timestamp"}}]}), "Must specify a fixed or calendar interval")]
#[case::bad_metric(json!({"metrics": [{"source_field": "t", "metrics": [{"percentiles": {}}]}]}), "Invalid metric type [percentiles] found in metrics")]
#[case::bad_field(json!({"bogus": 1}), "Invalid field [bogus] found in Rollup.")]
#[case::bad_unit(json!({"schedule": {"interval": {"period": 1, "unit": "Fortnights"}}}), "No enum constant java.time.temporal.ChronoUnit.FORTNIGHTS")]
fn opensearch_refusals_keep_its_messages(#[case] overrides: Value, #[case] reason: &str) {
    let err = parse(&overrides).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::IllegalArgumentException, reason)
    );
}

#[rstest]
#[case::month(json!({"dimensions": [{"date_histogram": {"source_field": "@timestamp", "calendar_interval": "1M"}}]}), "Edgewit does not support the rollup calendar_interval [1M]; use a fixed width up to 1w")]
#[case::zone(json!({"dimensions": [{"date_histogram": {"source_field": "@timestamp", "fixed_interval": "1h", "timezone": "Europe/Helsinki"}}]}), "Edgewit supports rollup date histograms in UTC only")]
#[case::cron(json!({"schedule": {"cron": {"expression": "0 * * * *", "timezone": "UTC"}}}), "Edgewit supports only an interval schedule for rollup jobs, not cron")]
fn what_edgewit_does_not_support_is_refused_by_name(
    #[case] overrides: Value,
    #[case] reason: &str,
) {
    let err = parse(&overrides).unwrap_err();
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(err.reason, reason);
}

#[rstest]
#[case("", ErrorKind::ParseException)]
#[case("{nope", ErrorKind::ParseException)]
fn bodies_that_are_not_json_objects_are_parse_errors(#[case] body: &str, #[case] kind: ErrorKind) {
    assert_eq!(
        Job::parse("r1", body.as_bytes(), NOW).unwrap_err().kind,
        kind
    );
}
