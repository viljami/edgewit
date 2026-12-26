use rstest::rstest;

use super::*;
use crate::detectors::store::Entry;

fn entry(features: &Value) -> Entry {
    Entry {
        version: 1,
        seq_no: 0,
        detector: json!({
            "name": "d", "time_field": "t", "indices": ["i"], "feature_attributes": features,
            "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}}
        }),
        user: None,
        since: 0,
        job: None,
        live: None,
        past: None,
    }
}

/// `count` detectors with a feature: `0`, `1` and so on.
fn stored(count: usize) -> Stored {
    let mut stored = Stored::default();
    for at in 0..count {
        let features = json!([{"feature_name": "a", "aggregation_query": {"a": {}}}]);
        stored.put(&at.to_string(), entry(&features));
    }
    stored
}

const RANGE: Option<(i64, i64)> = Some((1, 2));

#[test]
fn a_detector_is_turned_on_and_off_once() {
    let mut stored = stored(1);
    assert_eq!(
        end(&mut stored, "0", false),
        Ok("0".into()),
        "it is off already"
    );
    assert_eq!(begin(&mut stored, "0", "t".into(), None), Ok("0".into()));
    assert!(stored.detectors["0"].on_since().is_some());
    let twice = begin(&mut stored, "0", "t".into(), None).expect_err("a refusal");
    assert_eq!(twice.reason, "Anomaly detector job is already running: 0");
    assert_eq!(end(&mut stored, "0", false), Ok("0".into()));
    let twice = end(&mut stored, "0", false).expect_err("a refusal");
    assert_eq!(
        (twice.status, twice.reason.as_str()),
        (200, "job is already stopped: 0")
    );
    let entry = &stored.detectors["0"];
    assert_eq!(entry.on_since(), None);
    assert_eq!(
        entry.live.as_ref().map(|task| task.state),
        Some(Doing::Stopped)
    );
}

#[test]
fn a_look_at_old_documents_is_beside_the_job() {
    let mut stored = stored(1);
    assert_eq!(begin(&mut stored, "0", "t".into(), RANGE), Ok("t".into()));
    assert_eq!(stored.detectors["0"].on_since(), None);
    let twice = begin(&mut stored, "0", "u".into(), RANGE).expect_err("a refusal");
    assert_eq!(twice.reason, "Config is already running");
    assert_eq!(end(&mut stored, "0", true), Ok("t".into()));
    let twice = end(&mut stored, "0", true).expect_err("a refusal");
    assert_eq!(
        (twice.status, twice.reason.as_str()),
        (404, "No running task found")
    );
}

#[test]
fn ten_look_at_old_documents_at_once() {
    let mut stored = stored(11);
    for at in 0..10 {
        assert!(begin(&mut stored, &at.to_string(), "t".into(), RANGE).is_ok());
    }
    let refusal = begin(&mut stored, "10", "t".into(), RANGE).expect_err("a refusal");
    assert_eq!(refusal.reason, "No available task slot");
}

#[rstest]
#[case::none(json!([]), "Can't start job as no features configured")]
#[case::none_that_is_enabled(
    json!([{"feature_name": "a", "feature_enabled": false, "aggregation_query": {"a": {}}}]),
    "Can't start job as no enabled features configured"
)]
fn a_detector_needs_a_feature_to_run(#[case] features: Value, #[case] reason: &str) {
    let mut stored = Stored::default();
    stored.put("0", entry(&features));
    let refusal = begin(&mut stored, "0", "t".into(), None).expect_err("a refusal");
    assert_eq!(refusal.reason, reason);
}

#[rstest]
#[case::in_order(json!({"start_time": 1, "end_time": 2}), Ok((1, 2)))]
#[case::none_between(json!({"start_time": 2, "end_time": 2}), Err("Detection data range's end time must be after start time"))]
#[case::one(json!({"start_time": 2}), Err("Detection data range's start and end time must not be null"))]
fn a_look_at_old_documents_has_two_times(
    #[case] body: Value,
    #[case] expected: Result<(i64, i64), &str>,
) {
    let found = range(&body);
    let found = found
        .as_ref()
        .map(|times| *times)
        .map_err(crate::error::OpenSearchError::reason);
    assert_eq!(found, expected);
}
