//! JSON responses, honoring OpenSearch's `?pretty` parameter.

use axum::{
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
};
use serde_json::Value;

use crate::error::OpenSearchError;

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
            _ => Err(OpenSearchError::illegal_argument(format!(
                "Failed to parse value [{value}] as only [true] or [false] are allowed."
            ))
            .into_response()),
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

#[cfg(test)]
mod tests;
