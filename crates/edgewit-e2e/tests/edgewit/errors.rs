//! Structured OpenSearch errors for unknown routes (400) and wrong methods (405).
//!
//! Documented divergence (spec §1): real OpenSearch answers these with a plain string, Edgewit with the spec §5
//! error shape carrying OpenSearch's wording in `reason`. That is why these tests live in the Edgewit-only suite.

use edgewit_e2e::base_url;
use reqwest::{Method, Response, header};
use rstest::rstest;
use serde_json::{Value, json};

use crate::raw_http::send_raw;
use crate::response::assert_json_content_type;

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
    assert_json_content_type(&response);
    let body: Value = response.json().await.unwrap();
    assert_eq!(&body, expected);
}

#[rstest]
#[case::t001_ac13_get_unknown_route(Method::GET, "/_nope/_nope/_nope/_nope")]
// `/logs` itself is an index route since T-50; one more segment keeps it unknown.
#[case::t001_ac14_index_route_with_query(Method::GET, "/logs/_nope?pretty")]
#[case::t001_ac14_post_unknown_route(Method::POST, "/_nope/_nope/_nope/_nope")]
#[tokio::test]
async fn t001_unknown_route_is_structured_400_with_uri_and_method(
    #[case] method: Method,
    #[case] path_and_query: &str,
) {
    let reason = format!("no handler found for uri [{path_and_query}] and method [{method}]");

    let response = send(method, path_and_query).await;

    assert_error(
        response,
        400,
        &error_body("illegal_argument_exception", &reason, 400),
    )
    .await;
}

#[rstest]
#[case::root(Method::DELETE, "/", &["GET", "HEAD"])]
#[case::health(Method::POST, "/_cluster/health", &["GET"])]
#[tokio::test]
async fn t001_ac15_wrong_method_is_structured_405(
    #[case] method: Method,
    #[case] path: &str,
    #[case] allowed: &[&str],
) {
    let reason = format!(
        "Incorrect HTTP method for uri [{path}] and method [{method}], allowed: [{}]",
        allowed.join(", ")
    );

    let response = send(method, path).await;

    let allow = response
        .headers()
        .get(header::ALLOW)
        .expect("405 must carry an Allow header")
        .to_str()
        .unwrap();
    let mut listed: Vec<&str> = allow.split(',').map(str::trim).collect();
    listed.sort_unstable();
    assert_eq!(listed, allowed, "Allow header {allow:?}");
    assert_error(
        response,
        405,
        &error_body("method_not_allowed_exception", &reason, 405),
    )
    .await;
}

#[tokio::test]
async fn t017_ac1_percent_encoded_uri_is_echoed_undecoded() {
    let path = "/a%20b%22c%5C";

    let response = send(Method::GET, path).await;

    assert_error(
        response,
        400,
        &error_body(
            "illegal_argument_exception",
            "no handler found for uri [/a%20b%22c%5C] and method [GET]",
            400,
        ),
    )
    .await;
}

#[tokio::test]
async fn t017_ac2_raw_quote_and_backslash_are_echoed_as_received() {
    let response = send_raw("GET /a\"b\\c HTTP/1.1").await;

    assert_eq!(response.status, 400);
    response.assert_json_content_type();
    let body: Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(
        body,
        error_body(
            "illegal_argument_exception",
            "no handler found for uri [/a\"b\\c] and method [GET]",
            400,
        )
    );
}

/// Read off a raw socket so that any body bytes the server wrongly sends are seen; an HTTP client would drop
/// them for HEAD.
#[tokio::test]
async fn t017_ac3_head_unknown_route_is_400_without_body() {
    let response = send_raw("HEAD /_nope HTTP/1.1").await;

    assert_eq!(response.status, 400);
    response.assert_json_content_type();
    assert!(
        response.body.is_empty(),
        "HEAD body was {:?}",
        String::from_utf8_lossy(&response.body)
    );
}
