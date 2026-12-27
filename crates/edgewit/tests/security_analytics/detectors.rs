//! The API of the detectors.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{App, FAILED, detector, id_of};

#[tokio::test]
async fn a_detector_is_made_read_and_replaced() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let body = detector("sign-ins", &[&rule]);
    let (status, made) = app.call("POST ~/detectors", Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = id_of(&made);
    assert_eq!(made["_version"], 1);
    let shown = &made["detector"];
    for field in [
        "name",
        "detector_type",
        "enabled",
        "schedule",
        "inputs",
        "triggers",
    ] {
        assert_eq!(shown[field], body[field], "{field}");
    }
    let is_time = |time: &Value| time.as_str().is_some_and(|time| time.ends_with('Z'));
    assert!(is_time(&shown["enabled_time"]) && is_time(&shown["last_update_time"]));
    let one = format!("~/detectors/{id}");
    assert_eq!(app.ok(&format!("GET {one}"), None).await, made);

    let mut other = body.clone();
    other["name"] = json!("other");
    let changed = app.ok(&format!("PUT {one}"), Some(other.clone())).await;
    assert_eq!(
        (&changed["_id"], &changed["_version"]),
        (&json!(id), &json!(2))
    );
    assert_eq!(changed["detector"]["name"], "other");
    assert_eq!(changed["detector"]["enabled_time"], shown["enabled_time"]);

    let gone = app.ok(&format!("DELETE {one}"), None).await;
    assert_eq!(gone, json!({"_id": id, "_version": 2}));
    let missing = format!("status_exception: Detector with {id} is not found");
    for (request, body) in [("DELETE", None), ("PUT", Some(other))] {
        let refused = app.refused(&format!("{request} {one}"), body).await;
        assert_eq!(refused, (404, missing.clone()));
    }
    let told = "security_analytics_exception: Detector not found. < status_exception";
    assert_eq!(
        app.refused(&format!("GET {one}"), None).await,
        (404, told.to_owned())
    );
}

#[tokio::test]
async fn detectors_are_searched() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    for name in ["ann", "bob"] {
        app.ok("POST ~/detectors", Some(detector(name, &[&rule])))
            .await;
    }
    let query =
        json!({"nested": {"path": "detector", "query": {"match": {"detector.name": "bob"}}}});
    let found = app
        .ok("POST ~/detectors/_search", Some(json!({"query": query})))
        .await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    let hit = &found["hits"]["hits"][0];
    assert_eq!(hit["_index"], ".opensearch-sap-detectors-config");
    assert_eq!(hit["_source"]["name"], "bob");
    assert_eq!(hit["_source"]["type"], "detector");
    assert!(hit["_source"]["enabled_time"].is_i64(), "in milliseconds");
}

#[rstest]
#[case::no_name("/name", json!(null), 400, "illegal_argument_exception: Detector name is null")]
#[case::no_type("/detector_type", json!("nope"), 400, "status_exception: Detector cannot be created as logtype nope does not exist")]
#[case::no_index("/inputs/0/detector_input/indices", json!(["nope"]), 404, "security_analytics_exception: Indices not found nope < status_exception")]
#[case::a_pattern("/inputs/0/detector_input/indices", json!(["log*"]), 400, "action_request_validation_exception: Validation Failed: 1: Index patterns are not supported for doc level monitors.;")]
#[case::no_rules("/inputs/0/detector_input/custom_rules", json!([]), 400, "status_exception: Detector cannot be created as no compatible rules were provided")]
#[case::unknown_rules("/inputs/0/detector_input/custom_rules", json!([{"id": "nope"}]), 400, "status_exception: Detector cannot be created as no compatible rules were provided")]
#[case::never("/schedule/period/interval", json!(0), 400, "illegal_argument_exception: Interval is not allowed to be 0 or negative")]
#[tokio::test]
async fn a_detector_is_refused(
    #[case] field: &str,
    #[case] value: Value,
    #[case] status: u16,
    #[case] told: &str,
) {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let mut body = detector("sign-ins", &[&rule]);
    *body.pointer_mut(field).expect("a field") = value;
    let refused = app.refused("POST ~/detectors", Some(body)).await;
    assert_eq!(refused, (status, told.to_owned()));
}

/// The job reads what has another number again, so none is used twice. Taking something away is a change too.
#[tokio::test]
async fn every_change_has_a_higher_number() {
    let app = App::start().await;
    let rule = app.rule("Failed", FAILED).await;
    let kinds = [
        ("detectors", detector("one", &[&rule])),
        ("correlation/rules", json!({"name": "a rule"})),
    ];
    let mut last = -1;
    for _ in 0..2 {
        for (kind, body) in &kinds {
            let made = app.ok(&format!("POST ~/{kind}"), Some(body.clone())).await;
            last = higher(&app, &format!("{kind}/_search"), &id_of(&made), last).await;
            app.ok(&format!("DELETE ~/{kind}/{}", id_of(&made)), None)
                .await;
        }
        let other = app.rule("Other", FAILED).await;
        last = higher(&app, "rules/_search?pre_packaged=false", &other, last).await;
        app.ok(&format!("DELETE ~/rules/{other}"), None).await;
    }
}

/// The number of what `search` finds as `id`, which leaves room for a deletion after `last`.
async fn higher(app: &App, search: &str, id: &str, last: i64) -> i64 {
    let all = json!({"query": {"match_all": {}}});
    let found = app.ok(&format!("POST ~/{search}"), Some(all)).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let hit = hits
        .iter()
        .find(|hit| hit["_id"] == id)
        .expect("the new one");
    let number = hit["_seq_no"].as_i64().expect("a number");
    assert!(number > last + 1, "{search}: {number} after {last}");
    number
}
