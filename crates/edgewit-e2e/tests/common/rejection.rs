//! A `PUT /{index}` that must be refused, shared by the compat and Edgewit suites.
//!
//! Only `error.type`, `error.reason` and their `root_cause[0]` copy are checked: whether `error.index` is present
//! differs per error (OpenSearch omits it for settings errors; ADR 0005 adds it only when set), and the tasks do not
//! pin it.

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
/// structured error shape and that no index exists afterwards.
pub async fn refused_create(prefix: &str, body: &str) -> Refusal {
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
    structured_error(&error_body)
}

fn structured_error(body: &Value) -> Refusal {
    assert_eq!(body["status"], 400, "{body}");
    let error = &body["error"];
    let root_cause = &body["error"]["root_cause"][0];
    let text = |value: &Value, field: &str| {
        value[field]
            .as_str()
            .unwrap_or_else(|| panic!("{field} is not a string in {body}"))
            .to_owned()
    };
    let refusal = Refusal {
        error_type: text(error, "type"),
        reason: text(error, "reason"),
    };
    assert_eq!(text(root_cause, "type"), refusal.error_type, "{body}");
    assert_eq!(text(root_cause, "reason"), refusal.reason, "{body}");
    refusal
}
