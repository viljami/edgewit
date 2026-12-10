//! A `PUT /{index}` that must be refused, shared by the compat and Edgewit suites.
//!
//! Only `error.type`, `error.reason` and `root_cause[0]` are checked: whether `error.index` is present differs per
//! error (OpenSearch omits it for settings errors; ADR 0005 adds it only when set), and the tasks do not pin it.
//!
//! Most refusals repeat `error` in `root_cause[0]` ([`refused_create`]). A mapping error does not: OpenSearch wraps
//! it, so `error.reason` reads `Failed to parse mapping [_doc]: ...` and the mapper's own message is only in
//! `root_cause[0]` ([`refused_create_root_cause`]).

use edgewit_e2e::base_url;
use reqwest::{StatusCode, header::CONTENT_TYPE};
use serde_json::Value;

use crate::{
    index::{delete_index_quietly, unique_name},
    response::{assert_json_content_type, get},
};

/// The `error` object of a refused create.
pub struct Refusal {
    pub error_type: String,
    pub reason: String,
}

/// `PUT /{name}` under a fresh name with `body` sent byte for byte (it may be invalid JSON). Asserts a 400 with the
/// structured error shape, `root_cause[0]` a copy of `error`, and that no index exists afterwards.
pub async fn refused_create(prefix: &str, body: &str) -> Refusal {
    let error_body = refused_create_body(prefix, body).await;
    let refusal = structured_error(&error_body);
    let root_cause = root_cause(&error_body);
    assert_eq!(root_cause.error_type, refusal.error_type, "{error_body}");
    assert_eq!(root_cause.reason, refusal.reason, "{error_body}");
    refusal
}

/// Like [`refused_create`], for an error whose `root_cause[0]` has the same type as `error` but its own reason.
/// Returns `root_cause[0]`.
pub async fn refused_create_root_cause(prefix: &str, body: &str) -> Refusal {
    let error_body = refused_create_body(prefix, body).await;
    let refusal = structured_error(&error_body);
    let root_cause = root_cause(&error_body);
    assert_eq!(root_cause.error_type, refusal.error_type, "{error_body}");
    root_cause
}

/// The JSON body of a refused `PUT /{name}` under a fresh name, after checking its status, its content type and that
/// no index exists afterwards.
async fn refused_create_body(prefix: &str, body: &str) -> Value {
    let name = unique_name(prefix);

    let response = reqwest::Client::new()
        .put(format!("{}/{name}", base_url()))
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_owned())
        .send()
        .await
        .unwrap();

    let status = response.status();
    assert_json_content_type(&response);
    let error_body: Value = response.json().await.unwrap();
    let status_after = get(&format!("/{name}")).await.status();
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {error_body}");
    assert_eq!(
        status_after,
        StatusCode::NOT_FOUND,
        "{body} created an index"
    );
    error_body
}

/// `error`, after checking the body's `status`.
fn structured_error(body: &Value) -> Refusal {
    assert_eq!(body["status"], 400, "{body}");
    refusal_at(body, "/error")
}

fn root_cause(body: &Value) -> Refusal {
    refusal_at(body, "/error/root_cause/0")
}

fn refusal_at(body: &Value, pointer: &str) -> Refusal {
    let text = |field: &str| {
        body.pointer(&format!("{pointer}/{field}"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{pointer}/{field} is not a string in {body}"))
            .to_owned()
    };
    Refusal {
        error_type: text("type"),
        reason: text("reason"),
    }
}
