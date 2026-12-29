//! JSON responses, honoring OpenSearch's `?pretty` parameter.

use axum::{
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
};
use serde_json::Value;

use crate::params;

/// Whether the query asks for pretty output. Like OpenSearch's `paramAsBoolean`, an empty value means `true`
/// and anything other than `true` or `false` (case-sensitive) is a 400. The last `pretty` wins, as in OpenSearch.
///
/// # Errors
///
/// A 400 response when `pretty` has a non-boolean value.
pub fn is_pretty(params: &[(String, String)]) -> Result<bool, Response> {
    Ok(params::boolean(params, "pretty")?.unwrap_or(false))
}

/// A 200 `application/json` response with `value` as the body, multi-line when `pretty` is set.
#[must_use]
pub fn json(value: &Value, pretty: bool) -> Response {
    let body = if pretty {
        format!("{value:#}\n")
    } else {
        // Writing a `Value` as text goes through a formatter, piece by piece.
        serde_json::to_string(value).unwrap_or_default()
    };
    ([(CONTENT_TYPE, "application/json; charset=UTF-8")], body).into_response()
}

#[cfg(test)]
mod tests;
