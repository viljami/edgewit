//! The API of the rules.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{App, FAILED, id_of, refusal, sigma};

#[tokio::test]
async fn a_rule_is_kept_as_it_was_written() {
    let app = App::start().await;
    let text = sigma("Failed", FAILED);
    let (status, made) = app
        .send("POST ~/rules?category=LINUX", Some(text.clone()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = id_of(&made);
    let rule = json!({
        "category": "linux",
        "title": "Failed",
        "log_source": "",
        "description": "Somebody tried a wrong password",
        "references": [{"value": "https://example.com/rule"}],
        "tags": [{"value": "attack.initial_access"}],
        "level": "high",
        "false_positives": [{"value": "Forgetful people"}],
        "author": "ann",
        "status": "experimental",
        "last_update_time": "2026-01-02T00:00:00.000Z",
        "rule": text,
    });
    assert_eq!(made, json!({"_id": id, "_version": 1, "rule": rule}));

    let all = json!({"query": {"match_all": {}}});
    let found = app
        .ok("POST ~/rules/_search?pre_packaged=false", Some(all.clone()))
        .await;
    let hit = &found["hits"]["hits"][0];
    assert_eq!(hit["_id"], id);
    assert_eq!(hit["_index"], ".opensearch-sap-custom-rules-config");
    assert_eq!(hit["_version"], 1);
    assert_eq!(hit["_source"]["title"], "Failed");
    let queries = json!([{"value": "event: \"failed\""}]);
    assert_eq!(hit["_source"]["queries"], queries);
    for own in ["", "?pre_packaged=true"] {
        let found = app
            .ok(&format!("POST ~/rules/_search{own}"), Some(all.clone()))
            .await;
        assert_eq!(found["hits"]["total"]["value"], 0, "none come with Edgewit");
    }
}

#[rstest]
#[case::a_word(json!({"match": {"title": "sudo"}}), "Bad sudo")]
#[case::nested(json!({"nested": {"path": "rule", "query": {"match": {"rule.title": "sudo"}}}}), "Bad sudo")]
#[case::a_level(json!({"bool": {"must_not": {"match": {"rule.title": "sudo"}}, "must": {"match": {"rule.level": "high"}}}}), "Failed")]
#[tokio::test]
async fn rules_are_searched(#[case] query: Value, #[case] title: &str) {
    let app = App::start().await;
    for title in ["Failed", "Bad sudo"] {
        app.rule(title, FAILED).await;
    }
    let found = app
        .ok(
            "POST ~/rules/_search?pre_packaged=false",
            Some(json!({"query": query})),
        )
        .await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
    assert_eq!(found["hits"]["hits"][0]["_source"]["title"], title);
}

#[tokio::test]
async fn a_rule_is_replaced_and_deleted() {
    let app = App::start().await;
    let id = app.rule("Failed", FAILED).await;
    let text = Some(sigma("Other", FAILED));
    let request = format!("PUT ~/rules/{id}?category=linux");
    let (status, answer) = app.send(&request, text.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&answer["_id"], &answer["_version"]),
        (&json!(id), &json!(2))
    );
    assert_eq!(answer["rule"]["title"], "Other");
    let (status, answer) = app.send("PUT ~/rules/mine?category=linux", text).await;
    assert_eq!(status, StatusCode::OK, "a new id is taken");
    assert_eq!(
        (&answer["_id"], &answer["_version"]),
        (&json!("mine"), &json!(1))
    );

    let request = format!("DELETE ~/rules/{id}");
    let gone = app.ok(&request, None).await;
    assert_eq!(gone, json!({"_id": id, "_version": 2}));
    let missing = format!("status_exception: Rule with {id} is not found");
    assert_eq!(app.refused(&request, None).await, (404, missing));
}

#[tokio::test]
async fn a_rule_of_a_detector_changes_only_by_force() {
    let app = App::start().await;
    let id = app.rule("Failed", FAILED).await;
    let kept = app.rule("Kept", FAILED).await;
    let detector = app.detector(&[&id, &kept]).await;
    let text = Some(sigma("Good", "  one:\n    event: good\n  condition: one"));
    let request = format!("PUT ~/rules/{id}?category=linux");
    let (status, answer) = app.send(&request, text.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let used = format!("Rule with id {id} is actively used by detectors.");
    let by_force = "can be forced by setting forced flag to true";
    let told = format!("security_analytics_exception: {used} Update {by_force} < status_exception");
    assert_eq!(refusal(&answer), told);
    let (status, _) = app.send(&format!("{request}&forced=true"), text).await;
    assert_eq!(status, StatusCode::OK);
    app.sign_in("1", "good", "ann").await;
    let found = app.findings("", 1).await;
    assert_eq!(
        found[0]["queries"][0]["name"], "Good",
        "the new one is used"
    );

    let request = format!("DELETE ~/rules/{id}");
    let told = format!("status_exception: {used} Deletion {by_force}");
    assert_eq!(app.refused(&request, None).await, (400, told));
    app.ok(&format!("{request}?forced=true"), None).await;
    let detector = app.ok(&format!("GET ~/detectors/{detector}"), None).await;
    let input = &detector["detector"]["inputs"][0]["detector_input"];
    assert_eq!(input["custom_rules"], json!([{"id": kept}]));
}

#[rstest]
#[case::no_category("", FAILED, "illegal_argument_exception: Missing category")]
#[case::no_such_category(
    "?category=nope",
    FAILED,
    "security_analytics_exception: Invalid rule category nope < status_exception"
)]
#[case::no_condition("?category=linux", "  one:\n    event: x", r#"security_analytics_exception: {"SigmaConditionError":"Sigma rule must contain at least one condition"}"#)]
#[case::a_parameter(
    "?category=linux&foo=1",
    FAILED,
    "illegal_argument_exception: request [/_plugins/_security_analytics/rules] contains unrecognized parameter: [foo]"
)]
#[tokio::test]
async fn a_rule_is_refused(#[case] query: &str, #[case] detection: &str, #[case] told: &str) {
    let app = App::start().await;
    let text = Some(sigma("Failed", detection));
    let (status, answer) = app.send(&format!("POST ~/rules{query}"), text).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refusal(&answer), told);
}

#[tokio::test]
async fn the_types_of_logs_are_listed() {
    let app = App::start().await;
    let answer = app.ok("GET ~/rules/categories", None).await;
    let categories = answer["rule_categories"].as_array().expect("a list");
    assert_eq!(categories.len(), 23);
    let linux = json!({"key": "linux", "display_name": "linux"});
    assert!(categories.contains(&linux));
}

#[rstest]
#[case::rules("rules/_search?pre_packaged=false")]
#[case::detectors("detectors/_search")]
#[tokio::test]
async fn a_search_is_refused(#[case] path: &str) {
    let app = App::start().await;
    let request = format!("POST ~/{path}");
    let told = "parse_exception: request body or source parameter is required".to_owned();
    assert_eq!(app.refused(&request, None).await, (400, told));
    let rule = app.rule("Failed", FAILED).await;
    app.detector(&[&rule]).await;
    let query = json!({"query": {"fuzzy": {"title": "x"}}});
    let (status, told) = app.refused(&request, Some(query)).await;
    assert_eq!((status, told.contains("[fuzzy]")), (400, true), "{told}");
}
