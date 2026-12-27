//! Comments on alerts (ADR 0355).

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, many_errors, with};

const COMMENTS: &str = "/_plugins/_alerting/comments";

impl App {
    /// An alert that is open, and its monitor.
    async fn alarmed(&self, says: &str) -> (String, String) {
        let monitor = with(|monitor| {
            let action = &mut monitor["triggers"][0]["query_level_trigger"]["actions"][0];
            action["message_template"]["source"] = json!(says);
        });
        let monitor = self.create(monitor).await;
        self.run(&monitor).await;
        let (alerts, _) = self.alerts(&format!("?monitorId={monitor}")).await;
        (monitor, alerts[0]["id"].as_str().expect("an id").to_owned())
    }

    async fn comment(&self, alert: &str, says: &str) -> String {
        let made = self
            .ok(
                &format!("POST {COMMENTS}/{alert}"),
                Some(json!({"content": says})),
            )
            .await;
        made["_id"].as_str().expect("an id").to_owned()
    }

    async fn setting(&self, name: &str, value: Value) {
        let body = json!({"persistent": {format!("plugins.alerting.{name}"): value}});
        self.ok("PUT /_cluster/settings", Some(body)).await;
    }
}

#[tokio::test]
async fn a_comment_is_written_changed_found_and_deleted() {
    let app = App::start().await;
    let search = format!("POST {COMMENTS}/_search");
    let all = json!({"query": {"match_all": {}}});
    let none = app.ok(&search, Some(all.clone())).await;
    assert_eq!(none["hits"]["total"]["value"], 0);

    let (_, alert) = app.alarmed("x").await;
    let request = format!("POST {COMMENTS}/{alert}");
    let (status, made) = app
        .call(&request, Some(json!({"content": "disk is full"})))
        .await;
    assert_eq!(status.as_u16(), 201);
    let comment = &made["comment"];
    assert_eq!(
        (
            &comment["entity_id"],
            &comment["entity_type"],
            &comment["content"],
            &comment["user"]
        ),
        (
            &json!(alert),
            &json!("alert"),
            &json!("disk is full"),
            &Value::Null
        )
    );
    let one = format!("{COMMENTS}/{}", made["_id"].as_str().expect("an id"));
    app.comment(&alert, "second").await;
    let changed = app
        .ok(
            &format!("PUT {one}"),
            Some(json!({"content": "disk was full"})),
        )
        .await;
    assert_eq!(changed["_id"], made["_id"]);
    assert_eq!(changed["comment"]["created_time"], comment["created_time"]);
    assert!(changed["comment"]["last_updated_time"].is_i64());

    let query = json!({"query": {"match": {"content": "was"}}});
    let found = app.ok(&search, Some(query)).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    let hit = &found["hits"]["hits"][0];
    assert_eq!(
        (&hit["_id"], &hit["_source"]),
        (&made["_id"], &changed["comment"])
    );
    assert!(hit["_version"].is_u64() && hit["_seq_no"].is_u64());

    let gone = app.ok(&format!("DELETE {one}"), None).await;
    assert_eq!(gone, json!({"_id": made["_id"]}));
    let left = app.ok(&search, Some(all)).await;
    assert_eq!(left["hits"]["total"]["value"], 1);
}

/// The newest first, as many as the setting says.
#[tokio::test]
async fn messages_show_the_newest_comments() {
    let app = App::start().await;
    let (monitor, alert) = app
        .alarmed("says:{{#ctx.alert.comments}} {{content}}{{/ctx.alert.comments}}")
        .await;
    for says in ["one", "two", "three", "four"] {
        app.comment(&alert, says).await;
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    app.run(&monitor).await;
    app.setting("max_comments_per_notification", json!(1)).await;
    app.run(&monitor).await;
    app.setting("comments_enabled", json!(false)).await;
    app.run(&monitor).await;
    assert_eq!(
        app.heard(),
        ["says:", "says: four three two", "says: four", "says:"]
    );
}

#[tokio::test]
async fn an_alert_that_is_over_keeps_its_comments_and_takes_more() {
    let app = App::start().await;
    let (monitor, alert) = app.alarmed("x").await;
    app.comment(&alert, "one").await;
    app.ok("DELETE /logs/_doc/0?refresh=true", None).await;
    app.run(&monitor).await;
    app.comment(&alert, "what it was").await;
    let query = json!({"query": {"term": {"entity_id": alert}}});
    let found = app
        .ok(&format!("GET {COMMENTS}/_search"), Some(query))
        .await;
    assert_eq!(found["hits"]["total"]["value"], 2);
}

#[rstest]
#[case::none_there("max_comments_per_alert", json!(500), "nope", 404, "Alert not found")]
#[case::too_many(
    "max_comments_per_alert",
    json!(1),
    "",
    400,
    "This request would create more than the allowed number of Commentsfor this Alert: 1"
)]
#[case::too_long(
    "max_comment_character_length",
    json!(3),
    "",
    400,
    "Comment content exceeds max length of 3 characters"
)]
#[case::off("comments_enabled", json!(false), "", 403, "Comments for Alerting is currently disabled")]
#[tokio::test]
async fn a_comment_that_cannot_be_is_refused(
    #[case] setting: &str,
    #[case] value: Value,
    #[case] on: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let (_, alert) = app.alarmed("x").await;
    app.comment(&alert, "first").await;
    app.setting(setting, value).await;
    let on = if on.is_empty() { &alert } else { on };
    let request = format!("POST {COMMENTS}/{on}");
    let (_, answer) = app.call(&request, Some(json!({"content": "second"}))).await;
    assert_eq!(
        (&answer["status"], &answer["error"]["reason"]),
        (&json!(status), &json!(reason))
    );
}

#[rstest]
#[case::change("PUT /_plugins/_alerting/comments/nope", Some(json!({"content": "x"})), 404, "Comment not found")]
#[case::delete(
    "DELETE /_plugins/_alerting/comments/nope",
    None,
    404,
    "Comment not found"
)]
#[case::nothing(
    "POST /_plugins/_alerting/comments/nope",
    None,
    400,
    "request body is required"
)]
#[case::search_for_nothing(
    "POST /_plugins/_alerting/comments/_search",
    None,
    400,
    "request body or source parameter is required"
)]
#[case::bad_query(
    "POST /_plugins/_alerting/comments/_search",
    Some(json!({"query": {"zzz": {}}})),
    400,
    "unknown query [zzz]"
)]
#[tokio::test]
async fn what_is_not_there_is_refused(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let app = App::start().await;
    app.create(many_errors()).await;
    let (_, answer) = app.call(request, body).await;
    assert_eq!(
        (&answer["status"], &answer["error"]["reason"]),
        (&json!(status), &json!(reason))
    );
}
