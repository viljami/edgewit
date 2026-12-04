//! JSON responses, honoring OpenSearch's `?pretty` parameter.

use axum::{
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

/// Whether the query asks for pretty output. Like OpenSearch's `paramAsBoolean`, an empty value means `true`
/// and anything other than `true` or `false` (case-sensitive) is a 400. The last `pretty` wins, as in OpenSearch.
///
/// # Errors
///
/// A 400 response when `pretty` has a non-boolean value.
pub fn is_pretty(params: &[(String, String)]) -> Result<bool, Response> {
    match params.iter().rev().find(|(name, _)| name == "pretty") {
        None => Ok(false),
        Some((_, value)) => match value.as_str() {
            "" | "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(bad_request(&format!(
                "Failed to parse value [{value}] as only [true] or [false] are allowed."
            ))),
        },
    }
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

/// A 400 `illegal_argument_exception` in OpenSearch's error shape.
fn bad_request(reason: &str) -> Response {
    let cause = json!({ "type": "illegal_argument_exception", "reason": reason });
    let body = json!({
        "error": { "root_cause": [cause], "type": "illegal_argument_exception", "reason": reason },
        "status": 400,
    });
    (StatusCode::BAD_REQUEST, json(&body, false)).into_response()
}

#[cfg(test)]
mod tests;
