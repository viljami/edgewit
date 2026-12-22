use axum::http::Method;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Webhook, request, text, url_parameters};
use crate::{
    config::audit::{Audit, AuditType, Secret, WebhookFormat},
    security::audit::sink::tests::{capture, failed_login},
};

fn event() -> Value {
    json!({
        "audit_category": "FAILED_LOGIN",
        "audit_request_effective_user": "jo smith",
        "audit_rest_request_params": {"pretty": "true"},
        "audit_request_body": "",
        "audit_trace_task_id": null,
    })
}

#[test]
fn text_is_one_line_per_field_with_a_value() {
    assert_eq!(
        text(&event()),
        "audit_category: FAILED_LOGIN\naudit_request_effective_user: jo smith\n\
         audit_rest_request_params: {\"pretty\":\"true\"}"
    );
}

#[test]
fn url_parameters_encode_every_field() {
    assert_eq!(
        url_parameters(&event()),
        "?audit_category=FAILED_LOGIN&audit_request_body&audit_request_effective_user=jo%20smith\
         &audit_rest_request_params=%7B%22pretty%22%3A%22true%22%7D&audit_trace_task_id"
    );
}

#[rstest]
#[case::get(
    WebhookFormat::UrlParameterGet,
    Method::GET,
    true,
    "text/plain; charset=UTF-8",
    ""
)]
#[case::post_parameters(
    WebhookFormat::UrlParameterPost,
    Method::POST,
    true,
    "text/plain; charset=UTF-8",
    ""
)]
#[case::text(
    WebhookFormat::Text,
    Method::POST,
    false,
    "text/plain; charset=UTF-8",
    "audit_category: FAILED_LOGIN"
)]
#[case::json(
    WebhookFormat::Json,
    Method::POST,
    false,
    "application/json; charset=UTF-8",
    r#"{"audit_category":"FAILED_LOGIN"}"#
)]
#[case::slack(
    WebhookFormat::Slack,
    Method::POST,
    false,
    "application/json; charset=UTF-8",
    r#"{"text":"audit_category: FAILED_LOGIN"}"#
)]
fn each_format_has_its_request(
    #[case] format: WebhookFormat,
    #[case] method: Method,
    #[case] parameters: bool,
    #[case] content_type: &str,
    #[case] body: &str,
) {
    let event = json!({"audit_category": "FAILED_LOGIN"});
    let path = if parameters {
        "/hook?audit_category=FAILED_LOGIN"
    } else {
        "/hook"
    };
    assert_eq!(
        request(format, "/hook", &event),
        (method, path.to_owned(), content_type, body.to_owned())
    );
}

fn settings(url: String, format: WebhookFormat) -> Audit {
    let mut audit = Audit {
        kind: AuditType::Webhook,
        username: Some("auditor".to_owned()),
        password: Some(Secret("changeme".to_owned())),
        ..Audit::default()
    };
    audit.webhook.url = Some(url);
    audit.webhook.format = format;
    audit
}

#[tokio::test]
async fn an_event_is_posted_with_basic_authentication() {
    let (addr, mut received) = capture(200, "ok").await;
    let webhook = Webhook::new(&settings(
        format!("http://{addr}/hooks/audit"),
        WebhookFormat::Json,
    ))
    .expect("webhook");
    let event = failed_login("mallory").into_value();
    webhook.send(&event).await.expect("sent");

    let got = received.recv().await.expect("a request");
    assert_eq!(got.method, "POST");
    assert_eq!(got.uri, "/hooks/audit");
    assert_eq!(got.content_type, "application/json; charset=UTF-8");
    // auditor:changeme
    assert_eq!(got.authorization, "Basic YXVkaXRvcjpjaGFuZ2VtZQ==");
    let body: Value = serde_json::from_str(&got.body).expect("json");
    assert_eq!(body, event);
}

#[tokio::test]
async fn url_parameters_follow_the_urls_path() {
    let (addr, mut received) = capture(200, "ok").await;
    let webhook = Webhook::new(&settings(
        format!("http://{addr}/log"),
        WebhookFormat::UrlParameterGet,
    ))
    .expect("webhook");
    webhook
        .send(&json!({"audit_category": "FAILED_LOGIN"}))
        .await
        .expect("sent");

    let got = received.recv().await.expect("a request");
    assert_eq!(
        (got.method.as_str(), got.uri.as_str()),
        ("GET", "/log?audit_category=FAILED_LOGIN")
    );
}

#[rstest]
#[case::created(201)]
#[case::server_error(500)]
#[tokio::test]
async fn any_answer_but_200_fails(#[case] status: u16) {
    let (addr, _received) = capture(status, "no").await;
    let webhook =
        Webhook::new(&settings(format!("http://{addr}/"), WebhookFormat::Text)).expect("webhook");
    let err = webhook.send(&event()).await.unwrap_err();
    assert!(err.contains(&status.to_string()), "{err}");
}

#[tokio::test]
async fn an_unreachable_webhook_fails() {
    let webhook = Webhook::new(&settings(
        "http://127.0.0.1:1/".to_owned(),
        WebhookFormat::Text,
    ))
    .expect("webhook");
    let err = webhook.send(&event()).await.unwrap_err();
    assert!(err.starts_with("cannot reach the audit webhook"), "{err}");
}

#[test]
fn an_https_webhook_needs_its_authorities_file() {
    let mut audit = settings("https://hooks.example.com/".to_owned(), WebhookFormat::Text);
    audit.webhook.ssl.pemtrustedcas_filepath = Some("/nonexistent/ca.pem".into());
    let err = Webhook::new(&audit).err().expect("refused");
    assert!(
        err.contains("security.audit.webhook.ssl.pemtrustedcas_filepath"),
        "{err}"
    );
}
