//! `opensearch.notifications.core.*`.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{App, alone};

const DENIED: &str = "opensearch.notifications.core.http.host_deny_list";
const ANSWER: &str = "opensearch.notifications.core.http.socket_timeout";
const MAIL: &str = "opensearch.notifications.core.email.size_limit";
const HEADERS: &str = "opensearch.notifications.core.email.minimum_header_length";

/// The status and text of a test message to the channel `id`.
async fn test(app: &App, id: &str) -> (StatusCode, String) {
    let path = format!("POST /_plugins/_notifications/feature/test/{id}");
    let (status, answer) = app.call(&path, None).await;
    let told = answer["error"]["reason"].as_str().map_or_else(
        || answer.clone(),
        |reason| {
            let list = reason.split_once(": ").map_or(reason, |(_, list)| list);
            let list: Value =
                serde_json::from_str(list.trim_end_matches('}')).unwrap_or(Value::Null);
            if list.is_null() { json!(reason) } else { list }
        },
    );
    (status, told.to_string())
}

#[tokio::test]
async fn the_features_are_those_of_the_settings() {
    let app = alone(json!({
        "opensearch.notifications.core.allowed_config_types": ["webhook", "slack"],
        "opensearch.notifications.core.tooltip_support": false,
    }))
    .await;
    let features = app.ok("GET /_plugins/_notifications/features", None).await;
    let expected = json!({
        "allowed_config_type_list": ["webhook", "slack"],
        "plugin_features": {"tooltip_support": "false"},
    });
    assert_eq!(features, expected);
}

#[rstest]
#[case::address("127.0.0.1", false)]
#[case::network("127.0.0.0/8", false)]
#[case::another_network("10.0.0.0/8", true)]
#[tokio::test]
async fn nothing_goes_to_a_denied_host(#[case] denied: &str, #[case] arrives: bool) {
    let app = alone(json!({DENIED: [denied]})).await;
    app.channel("hook").await;
    let (status, told) = test(&app, "hook").await;
    assert_eq!(status.is_success(), arrives, "{told}");
    assert_eq!(app.heard(), usize::from(arrives));
    assert_eq!(
        told.contains(&format!("127.0.0.1 is denied: see {DENIED}")),
        !arrives,
        "{told}"
    );
}

#[tokio::test]
async fn a_server_has_as_long_as_the_setting_says() {
    let app = alone(json!({ANSWER: 300})).await;
    // The text of a test message has the id of its channel.
    app.channel("slowly").await;
    let (status, told) = test(&app, "slowly").await;
    assert!(!status.is_success());
    assert!(told.contains("no answer within 300ms"), "{told}");
}

/// No connection is needed to know it.
#[tokio::test]
async fn a_long_mail_is_not_sent() {
    let app = alone(json!({MAIL: 10_000, HEADERS: 9_990})).await;
    for (id, config) in [
        (
            "smtp",
            json!({"name": "s", "config_type": "smtp_account", "smtp_account": {
            "host": "127.0.0.1", "port": 1, "method": "none", "from_address": "a@example.com"}}),
        ),
        (
            "mail",
            json!({"name": "m", "config_type": "email", "email": {
            "email_account_id": "smtp", "recipient_list": [{"recipient": "b@example.com"}]}}),
        ),
    ] {
        let body = json!({"config_id": id, "config": config});
        app.ok("POST /_plugins/_notifications/configs", Some(body))
            .await;
    }
    let (status, told) = test(&app, "mail").await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(told.contains("Email size larger than 10000"), "{told}");
}

/// A name is compared with that in the URL.
#[rstest]
#[case::the_same("LOCALHOST", false)]
#[case::another("example.com", true)]
#[tokio::test]
async fn nothing_goes_to_a_denied_name(#[case] denied: &str, #[case] arrives: bool) {
    let mut app = alone(json!({DENIED: [denied]})).await;
    app.url = app.url.replace("127.0.0.1", "localhost");
    app.channel("hook").await;
    let (status, told) = test(&app, "hook").await;
    assert_eq!(status.is_success(), arrives, "{told}");
    assert_eq!(app.heard(), usize::from(arrives));
    let why = format!("localhost is denied: see {DENIED}");
    assert_eq!(told.contains(&why), !arrives, "{told}");
}
