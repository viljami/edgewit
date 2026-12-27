use rstest::rstest;

use super::*;

fn params(text: &str) -> Vec<(String, String)> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

const KNOWN: [(&str, &str); 3] = [("a", "linux"), ("b", "windows"), ("c", "linux")];

#[rstest]
#[case::one("detector_id=b", Ok(vec!["b"]))]
#[case::one_and_a_type("detector_id=b&detectorType=linux", Ok(vec!["b"]))]
#[case::a_type("detectorType=LINUX", Ok(vec!["a", "c"]))]
#[case::all("", Ok(vec!["a", "b", "c"]))]
#[case::no_such_id("detector_id=x", Err("Detector not found."))]
#[case::no_such_type("detectorType=dns", Err("No detectors found for provided type"))]
fn detectors_are_picked(#[case] asked: &str, #[case] expected: Result<Vec<&str>, &str>) {
    let params = params(asked);
    let picked = Whose::of(&params).pick(KNOWN.into_iter());
    let expected = expected.map_err(|reason| Refusal::new(404, Kind::Wrapped, reason));
    assert_eq!(picked, expected);
}

#[test]
fn without_detectors_there_is_nothing_to_ask() {
    let picked = Whose::All.pick(std::iter::empty());
    let expected = Refusal::new(404, Kind::Wrapped, "No detectors found");
    assert_eq!(picked, Err(expected));
}

fn filter(search: &Value) -> &[Value] {
    let filter = search["query"]["bool"]["filter"].as_array().unwrap();
    assert_eq!(filter[0], json!({"terms": {"monitor_id": ["d"]}}));
    &filter[1..]
}

#[rstest]
#[case::ids("findingIds=a,b", json!({"terms": {"id": ["a", "b"]}}))]
#[case::level("severity=high", json!({"term": {"queries.tags": "high"}}))]
#[case::threats("detectionType=Threat", json!({"match_none": {}}))]
#[case::times("startTime=3&endTime=x", json!({"range": {"timestamp": {"gte": 3, "lte": 9}}}))]
fn findings_are_picked(#[case] asked: &str, #[case] expected: Value) {
    let search = findings(&params(asked), &["d"], 9).unwrap();
    assert_eq!(filter(&search), [expected]);
}

#[rstest]
#[case::rules("detectionType=rules")]
#[case::only_a_start("startTime=3")]
#[case::nothing("")]
fn all_findings_are_picked(#[case] asked: &str) {
    let search = findings(&params(asked), &["d"], 9).unwrap();
    assert!(filter(&search).is_empty(), "{search}");
}

#[rstest]
#[case::severity("severityLevel=1", json!({"term": {"severity": "1"}}))]
#[case::severities("severityLevels=1,%202&severityLevel=ALL", json!({"terms": {"severity": ["1", "%202"]}}))]
#[case::state("alertState=ACTIVE", json!({"term": {"state": "ACTIVE"}}))]
#[case::states("alertStates=active, error", json!({"terms": {"state": ["ACTIVE", "ERROR"]}}))]
#[case::times("startTime=3&endTime=4", json!({"range": {"start_time": {"gte": 3, "lte": 4}}}))]
fn alerts_are_picked(#[case] asked: &str, #[case] expected: Value) {
    let search = alerts(&params(asked), &["d"], 9).unwrap();
    assert_eq!(filter(&search), [expected]);
}

#[rstest]
#[case::sort(
    "sortString=id",
    " 1: sortString [id] is not supported, supported values are [start_time, monitor_name.keyword, state, severity];"
)]
#[case::order(
    "sortOrder=up",
    " 1: sortOrder [up] is not supported, supported values are [asc, desc];"
)]
#[case::twice(
    "alertState=ACTIVE&alertStates=ERROR&severityLevel=1&severityLevels=2",
    " 1: only one of severityLevel and severityLevels can be specified; 2: only one of alertState and alertStates can be specified;"
)]
fn alerts_are_refused(#[case] asked: &str, #[case] expected: &str) {
    let refused = alerts(&params(asked), &["d"], 9).unwrap_err();
    let reason = format!("Validation Failed:{expected}");
    assert_eq!(refused, Refusal::new(400, Kind::Validation, reason));
}

#[test]
fn a_finding_is_shown_with_its_documents() {
    let kept = json!({
        "id": "f",
        "related_doc_ids": ["1"],
        "correlated_doc_ids": [],
        "monitor_id": "d",
        "monitor_name": "sign-ins",
        "index": "logins",
        "queries": [{"id": "r"}],
        "timestamp": 5,
    });
    let expected = json!({
        "detectorId": "d",
        "id": "f",
        "related_doc_ids": ["1"],
        "index": "logins",
        "queries": [{"id": "r"}],
        "timestamp": 5,
        "document_list": [{"id": "1"}],
    });
    assert_eq!(finding(kept, &[json!({"id": "1"})]), expected);
}

#[test]
fn an_alert_is_shown_with_times_that_people_read() {
    let kept = json!({
        "id": "a",
        "version": 1,
        "monitor_id": "d",
        "monitor_name": "sign-ins",
        "state": "ACTIVE",
        "finding_ids": ["f"],
        "start_time": 1_798_396_171_856_i64,
        "end_time": null,
    });
    let shown = alert(&kept);
    assert_eq!(
        (&shown["detector_id"], &shown["id"]),
        (&json!("d"), &json!("a"))
    );
    assert_eq!(
        (&shown["version"], &shown["finding_ids"]),
        (&json!(1), &json!(["f"]))
    );
    assert_eq!(shown["start_time"], "2026-12-27T18:29:31.856Z");
    assert_eq!(shown["end_time"], Value::Null);
    assert_eq!(shown.get("monitor_name"), None);
}
