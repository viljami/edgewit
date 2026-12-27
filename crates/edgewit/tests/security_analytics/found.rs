//! What detectors find: findings and alerts.

use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, FAILED, PATH, detector};

/// Those who sign in as `ann`, by an alias of the field.
const ANN: &str = "  one:\n    who|startswith: an\n  condition: one";

#[tokio::test]
async fn new_documents_are_held_against_the_rules() {
    let app = App::start().await;
    let failed = app.rule("Failed", FAILED).await;
    let ann = app.rule("Ann", ANN).await;
    let id = app.detector(&[&failed, &ann]).await;
    app.sign_in("1", "failed", "ann").await;
    app.sign_in("2", "good", "bob").await;
    app.sign_in("3", "good", "ann").await;
    let found = app
        .findings("?sortString=related_doc_ids&sortOrder=asc", 2)
        .await;
    let [first, second] = &found[..] else {
        panic!("{found:?}");
    };
    let query = |id: &str, name: &str, query: &str, field: &str| {
        json!({
            "id": id,
            "name": name,
            "fields": [],
            "query": query,
            "tags": ["high", "linux", "attack.initial_access"],
            "query_field_names": [field],
        })
    };
    let of_ann = query(&ann, "Ann", "who: an*", "who");
    let of_failed = query(&failed, "Failed", "event: \"failed\"", "event");
    assert_eq!(first["queries"], json!([of_failed, of_ann]));
    assert_eq!(second["queries"], json!([of_ann]));
    assert_eq!(first["detectorId"], id);
    assert_eq!(first["related_doc_ids"], json!(["1"]));
    assert_eq!(first["index"], "logins");
    let document = json!({
        "index": "logins",
        "id": "1",
        "found": true,
        "document": r#"{"event":"failed","user":"ann"}"#,
    });
    assert_eq!(first["document_list"], json!([document]));

    let alerts = app.alerts(&format!("?detector_id={id}"), 2).await;
    for alert in &alerts {
        assert_eq!(alert["detector_id"], id);
        assert_eq!(
            (&alert["trigger_id"], &alert["trigger_name"]),
            (&json!("t1"), &json!("bad"))
        );
        assert_eq!(
            (&alert["state"], &alert["severity"]),
            (&json!("ACTIVE"), &json!("1"))
        );
        assert!(alert["start_time"].is_string());
    }
    let monitors = app
        .ok("GET /_plugins/_alerting/monitors/alerts", None)
        .await;
    assert_eq!(monitors["totalAlerts"], 0, "they are none of a monitor");
    let findings = app
        .ok("GET /_plugins/_alerting/findings/_search", None)
        .await;
    assert_eq!(findings["total_findings"], 0);
}

#[tokio::test]
async fn a_detector_that_is_off_finds_nothing() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let mut off = detector("off", &[&rule]);
    off["enabled"] = json!(false);
    app.ok("POST ~/detectors", Some(off)).await;
    app.sign_in("1", "failed", "ann").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    app.findings("", 0).await;
}

/// More documents than a page of a search has, of which only the last matches.
#[tokio::test]
async fn a_detector_goes_through_many_documents() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    app.detector(&[&rule]).await;
    let mut bulk = "{\"index\":{}}\n{\"event\":\"good\"}\n".repeat(2500);
    bulk.push_str("{\"index\":{\"_id\":\"last\"}}\n{\"event\":\"failed\"}\n");
    let (status, _) = app
        .send("POST /logins/_bulk?refresh=true", Some(bulk))
        .await;
    assert!(status.is_success());
    let found = app.findings("", 1).await;
    assert_eq!(found[0]["related_doc_ids"], json!(["last"]));
}

#[rstest]
#[case::type_of_logs("?detectorType=linux", 2)]
#[case::level("?severity=high", 2)]
#[case::another_level("?severity=low", 0)]
#[case::words("?searchString=Failed", 1)]
#[case::threats("?detectionType=threat", 0)]
#[case::long_ago("?startTime=1&endTime=2", 0)]
#[tokio::test]
async fn findings_are_picked(#[case] query: &str, #[case] count: usize) {
    let app = App::start().await;
    let failed = app.rule("Failed", FAILED).await;
    let ann = app.rule("Ann", ANN).await;
    app.detector(&[&failed, &ann]).await;
    app.sign_in("1", "failed", "bob").await;
    app.sign_in("2", "good", "ann").await;
    let all = app.findings("", 2).await;
    app.findings(query, count).await;
    let id = all[0]["id"].as_str().expect("an id");
    let one = app.findings(&format!("?findingIds={id}"), 1).await;
    assert_eq!(one[0], all[0]);
}

#[tokio::test]
async fn alerts_are_acknowledged() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let id = app.detector(&[&rule]).await;
    app.sign_in("1", "failed", "ann").await;
    app.sign_in("2", "failed", "bob").await;
    let alerts = app.alerts("?alertState=ACTIVE", 2).await;
    let request = format!("POST ~/detectors/{id}/_acknowledge/alerts");
    let named = json!({"alerts": [alerts[0]["id"], "nope"]});
    let answer = app.ok(&request, Some(named.clone())).await;
    let wanted = json!({"acknowledged": [alerts[0]], "failed": [], "missing": ["nope"]});
    assert_eq!(answer, wanted);
    app.alerts("?alertStates=ACTIVE,ERROR", 1).await;
    let done = app.alerts("?alertState=ACKNOWLEDGED", 1).await;
    assert_eq!(done[0]["id"], alerts[0]["id"]);
    assert!(done[0]["acknowledged_time"].is_string());
    let again = app.ok(&request, Some(named)).await;
    assert_eq!(again["acknowledged"], json!([]));
    assert_eq!(again["missing"].as_array().map(Vec::len), Some(2));

    let none = Some(json!({"alerts": []}));
    let told = "action_request_validation_exception: Validation Failed: 1: alert ids list cannot be empty;";
    assert_eq!(app.refused(&request, none).await, (400, told.to_owned()));
    let other = "POST ~/detectors/nope/_acknowledge/alerts";
    let told = "security_analytics_exception: Detector not found. < status_exception";
    let named = Some(json!({"alerts": ["x"]}));
    assert_eq!(app.refused(other, named).await, (404, told.to_owned()));
}

#[tokio::test]
async fn the_alerts_of_a_deleted_detector_end() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let first = app.detector(&[&rule]).await;
    app.sign_in("1", "failed", "ann").await;
    app.alerts("", 1).await;
    app.ok(&format!("DELETE ~/detectors/{first}"), None).await;
    let history = "/.opensearch-sap-alerts-history-*/_search?expand_wildcards=all";
    for _ in 0..100 {
        let found: Value = app.ok(&format!("GET {history}"), None).await;
        if found["hits"]["total"]["value"] == 1 {
            assert_eq!(found["hits"]["hits"][0]["_source"]["state"], "DELETED");
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the alert is still open");
}

#[rstest]
#[case::no_such_type(
    "alerts?detectorType=windows",
    404,
    "security_analytics_exception: No detectors found for provided type < status_exception"
)]
#[case::no_such_detector(
    "findings/_search?detector_id=nope",
    404,
    "security_analytics_exception: Detector not found. < status_exception"
)]
#[case::a_sort(
    "alerts?sortOrder=up",
    400,
    "action_request_validation_exception: Validation Failed: 1: sortOrder [up] is not supported, supported values are [asc, desc];"
)]
#[case::a_parameter(
    "findings/_search?foo=1",
    400,
    "illegal_argument_exception: request [~/findings/_search] contains unrecognized parameter: [foo]"
)]
#[tokio::test]
async fn a_request_is_refused(#[case] path: &str, #[case] status: u16, #[case] told: &str) {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    app.detector(&[&rule]).await;
    let refused = app.refused(&format!("GET ~/{path}"), None).await;
    assert_eq!(refused, (status, told.replace('~', PATH)));
}
