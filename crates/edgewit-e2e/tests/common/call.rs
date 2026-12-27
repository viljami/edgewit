//! One-line JSON requests for compat tests: the status and the body.

use edgewit_e2e::{base_url, client};
use reqwest::{Method, StatusCode};
use serde_json::Value;

/// Sends `method path` with `body` as JSON (raw text, sent as is) and returns the status and the body as JSON:
/// `null` when it is empty (a HEAD answer), a string when it is not JSON.
pub async fn call(method: &str, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = client().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body.to_owned());
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    let body = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, body)
}

/// [`call`], asserting the status: the body.
pub async fn ok(method: &str, path: &str, body: Option<&str>) -> Value {
    let (status, answer) = call(method, path, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {path} -> {answer}");
    answer
}

/// [`call`], asserting that it created something: the body.
pub async fn created(method: &str, path: &str, body: &str) -> Value {
    let (status, answer) = call(method, path, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{method} {path} -> {answer}");
    answer
}

/// The error of a [`call`]: its status, `error.type` and `error.reason`.
pub async fn refused(method: &str, path: &str, body: Option<&str>) -> (u16, String, String) {
    let (status, answer) = call(method, path, body).await;
    let error = &answer["error"];
    (
        status.as_u16(),
        error["type"].as_str().unwrap_or_default().to_owned(),
        error["reason"].as_str().unwrap_or_default().to_owned(),
    )
}
