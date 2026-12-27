//! Comments on alerts (ADR 0355).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/comments/>

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";
const COMMENTS: &str = "/_plugins/_alerting/comments";

/// An index, a monitor of it that always fires, and its alert.
async fn alarmed() -> (String, String, String) {
    let index = unique_name("commented");
    assert!(put_index(&index, None).await.status().is_success());
    let monitor = json!({
        "type": "monitor",
        "name": "always",
        "monitor_type": "query_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": [index], "query": {"query": {"match_all": {}}}}}],
        "triggers": [{"query_level_trigger": {
            "id": "t",
            "name": "always",
            "severity": "1",
            "condition": {"script": {"source": "ctx.results[0].hits.total.value == 0", "lang": "painless"}},
            "actions": [],
        }}],
    });
    let made = created("POST", MONITORS, &monitor).await;
    let monitor = made["_id"].as_str().unwrap().to_owned();
    // OpenSearch makes its index of alerts for the first alert. Another monitor that runs at that moment fails, and makes none.
    let execute = format!("{MONITORS}/{monitor}/_execute");
    for _ in 0..100 {
        if ok("POST", &execute, None).await["error"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let alerts = ok(
        "GET",
        &format!("{MONITORS}/alerts?monitorId={monitor}"),
        None,
    )
    .await;
    let alert = alerts["alerts"][0]["id"].as_str().unwrap().to_owned();
    (index, monitor, alert)
}

#[tokio::test]
async fn a_comment_is_written_changed_found_and_deleted() {
    let (index, monitor, alert) = alarmed().await;
    let on_alert = format!("{COMMENTS}/{alert}");
    let made = created(
        "POST",
        &on_alert,
        &json!({"content": "disk is full", "more": 1}),
    )
    .await;
    let other = created("POST", &on_alert, &json!({"content": "  "})).await;
    let id = made["_id"].as_str().unwrap();
    let one = format!("{COMMENTS}/{id}");
    let change = json!({"content": "disk was full"}).to_string();
    let changed = ok("PUT", &one, Some(&change)).await;
    let refresh = "/.opensearch-alerting-comments-history-*/_refresh?expand_wildcards=all";
    ok("POST", refresh, None).await;
    let query = json!({"query": {"bool": {"must": {"match": {"content": "was"}}, "filter": {"term": {"entity_id": alert}}}}});
    let found = ok(
        "POST",
        &format!("{COMMENTS}/_search"),
        Some(&query.to_string()),
    )
    .await;
    let gone = ok("DELETE", &one, None).await;
    let missing = call("DELETE", &one, None).await;
    ok(
        "DELETE",
        &format!("{COMMENTS}/{}", other["_id"].as_str().unwrap()),
        None,
    )
    .await;
    ok("DELETE", &format!("{MONITORS}/{monitor}"), None).await;
    delete_index_quietly(&index).await;

    let mut comment = made["comment"].clone();
    let at = comment["created_time"].take();
    assert!(at.is_i64());
    let expected = json!({"entity_id": alert, "entity_type": "alert", "content": "disk is full", "created_time": null,
        "last_updated_time": null, "user": null});
    assert_eq!(comment, expected);
    assert_eq!(
        (&changed["_id"], &changed["comment"]["created_time"]),
        (&made["_id"], &at)
    );
    assert!(changed["comment"]["last_updated_time"].is_i64());
    assert_eq!(
        found["hits"]["total"],
        json!({"value": 1, "relation": "eq"})
    );
    let hit = &found["hits"]["hits"][0];
    assert_eq!((&hit["_id"], &hit["_version"]), (&made["_id"], &json!(2)));
    assert_eq!(hit["_source"], changed["comment"]);
    assert_eq!(gone, json!({"_id": id}));
    assert_eq!(
        missing,
        (StatusCode::NOT_FOUND, not_found("Comment not found"))
    );
}

fn not_found(reason: &str) -> Value {
    refusal(404, reason, "org.opensearch.OpenSearchStatusException")
}

fn refusal(status: u16, reason: &str, cause: &str) -> Value {
    json!({
        "error": {
            "root_cause": [{"type": "alerting_exception", "reason": reason}],
            "type": "alerting_exception",
            "reason": reason,
            "caused_by": {"type": "exception", "reason": format!("{cause}: {reason}")},
        },
        "status": status,
    })
}

#[rstest]
#[case::empty(Some(json!({"content": ""})), "Missing comment content")]
#[case::missing(Some(json!({})), "Missing comment content")]
#[case::null(Some(json!({"content": null})), "Missing comment content")]
#[case::too_long(
    Some(json!({"content": "y".repeat(2001)})),
    "Comment content exceeds max length of 2000 characters"
)]
#[tokio::test]
async fn a_comment_has_to_say_something_short(#[case] body: Option<Value>, #[case] reason: &str) {
    let (index, monitor, alert) = alarmed().await;
    let body = body.map(|body| body.to_string());
    let answer = call("POST", &format!("{COMMENTS}/{alert}"), body.as_deref()).await;
    ok("DELETE", &format!("{MONITORS}/{monitor}"), None).await;
    delete_index_quietly(&index).await;
    let expected = refusal(400, reason, "java.lang.IllegalArgumentException");
    assert_eq!(answer, (StatusCode::BAD_REQUEST, expected));
}

#[tokio::test]
async fn what_is_not_there_is_refused() {
    let nope = format!("{COMMENTS}/{}", unique_name("nope"));
    let says = json!({"content": "a"}).to_string();
    let on_nothing = call("POST", &nope, Some(&says)).await;
    let change = call("PUT", &nope, Some(&says)).await;
    let nothing = call("POST", &nope, None).await;
    let parameter = call("POST", &format!("{nope}?refresh=true"), Some(&says)).await;
    let search = format!("{COMMENTS}/_search");
    let no_query = call("GET", &search, None).await;
    assert_eq!(
        on_nothing,
        (StatusCode::NOT_FOUND, not_found("Alert not found"))
    );
    assert_eq!(
        change,
        (StatusCode::NOT_FOUND, not_found("Comment not found"))
    );
    let plain = |kind: &str, reason: &str| {
        let error = json!({"root_cause": [{"type": kind, "reason": reason}], "type": kind, "reason": reason});
        (
            StatusCode::BAD_REQUEST,
            json!({"error": error, "status": 400}),
        )
    };
    assert_eq!(
        nothing,
        plain("parse_exception", "request body is required")
    );
    let reason = "request body or source parameter is required";
    assert_eq!(no_query, plain("parse_exception", reason));
    let reason = format!("request [{nope}] contains unrecognized parameter: [refresh]");
    assert_eq!(parameter, plain("illegal_argument_exception", &reason));
}
