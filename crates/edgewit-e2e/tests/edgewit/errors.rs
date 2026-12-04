//! Structured OpenSearch errors for unknown routes (400) and wrong methods (405).
//!
//! Documented divergence (spec §1): real OpenSearch answers these with a plain string, Edgewit with the spec §5
//! error shape carrying OpenSearch's wording in `reason`. That is why these tests live in the Edgewit-only suite.

use edgewit_e2e::base_url;
use reqwest::{Method, Response, header};
use rstest::rstest;
use serde_json::{Value, json};

/// The spec §5 error body for `error_type` and `reason` with HTTP `status`.
fn error_body(error_type: &str, reason: &str, status: u16) -> Value {
    json!({
        "error": {
            "root_cause": [{"type": error_type, "reason": reason}],
            "type": error_type,
            "reason": reason,
        },
        "status": status,
    })
}

async fn send(method: Method, path_and_query: &str) -> Response {
    reqwest::Client::new()
        .request(method, format!("{}{path_and_query}", base_url()))
        .send()
        .await
        .unwrap()
}

/// Asserts status, a JSON content type and the exact body.
async fn assert_error(response: Response, status: u16, expected: &Value) {
    assert_eq!(response.status().as_u16(), status);
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        content_type.starts_with("application/json"),
        "Content-Type {content_type:?} does not start with application/json"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(&body, expected);
}

/// Asserts the 400 `illegal_argument_exception` for an unknown route.
async fn assert_no_handler(method: Method, path_and_query: &str) {
    let reason = format!("no handler found for uri [{path_and_query}] and method [{method}]");
    let response = send(method, path_and_query).await;
    assert_error(
        response,
        400,
        &error_body("illegal_argument_exception", &reason, 400),
    )
    .await;
}

#[tokio::test]
async fn t001_ac13_unknown_route_is_structured_400() {
    assert_no_handler(Method::GET, "/_nope/_nope/_nope/_nope").await;
}

#[rstest]
#[case::index_route_with_query(Method::GET, "/logs?pretty")]
#[case::post_unknown_route(Method::POST, "/_nope/_nope/_nope/_nope")]
#[tokio::test]
async fn t001_ac14_unknown_route_reason_has_uri_and_method(
    #[case] method: Method,
    #[case] path_and_query: &str,
) {
    assert_no_handler(method, path_and_query).await;
}

#[tokio::test]
async fn t001_ac15_root_wrong_method_is_structured_405() {
    let response = send(Method::DELETE, "/").await;

    let allow = response
        .headers()
        .get(header::ALLOW)
        .expect("405 must carry an Allow header")
        .to_str()
        .unwrap();
    let mut allowed: Vec<&str> = allow.split(',').map(str::trim).collect();
    allowed.sort_unstable();
    assert_eq!(allowed, ["GET", "HEAD"], "Allow header {allow:?}");

    let reason = "Incorrect HTTP method for uri [/] and method [DELETE], allowed: [GET, HEAD]";
    assert_error(
        response,
        405,
        &error_body("method_not_allowed_exception", reason, 405),
    )
    .await;
}

#[tokio::test]
async fn t001_ac15_health_wrong_method_is_structured_405() {
    let response = send(Method::POST, "/_cluster/health").await;

    let allow = response
        .headers()
        .get(header::ALLOW)
        .expect("405 must carry an Allow header")
        .to_str()
        .unwrap();
    let allowed: Vec<&str> = allow.split(',').map(str::trim).collect();
    assert_eq!(allowed, ["GET"], "Allow header {allow:?}");

    let reason =
        "Incorrect HTTP method for uri [/_cluster/health] and method [POST], allowed: [GET]";
    assert_error(
        response,
        405,
        &error_body("method_not_allowed_exception", reason, 405),
    )
    .await;
}
