//! JSON responses, honoring OpenSearch's `?pretty` parameter.

use axum::{
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
};
use serde_json::Value;

/// Whether the query asks for pretty output: `?pretty` or `?pretty=true`, as in OpenSearch.
#[must_use]
pub fn is_pretty(params: &[(String, String)]) -> bool {
    params
        .iter()
        .any(|(name, value)| name == "pretty" && (value.is_empty() || value == "true"))
}

/// A 200 `application/json` response with `value` as the body, multi-line when `pretty` is set.
#[must_use]
pub fn json(value: &Value, pretty: bool) -> Response {
    let body = if pretty {
        format!("{value:#}\n")
    } else {
        value.to_string()
    };
    ([(CONTENT_TYPE, "application/json; charset=UTF-8")], body).into_response()
}
