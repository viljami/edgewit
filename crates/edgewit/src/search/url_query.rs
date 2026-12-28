//! The `q` URL parameter of `_search`, `_count` and the requests by query: a `query_string` query that replaces the body's query, as in OpenSearch.

use axum::body::Bytes;
use serde_json::{Map, Value};

use crate::{error::OpenSearchError, params};

/// The URL parameters that shape the `q` query, with the `query_string` option each one sets.
const OPTIONS: &[(&str, &str)] = &[
    ("df", "default_field"),
    ("default_operator", "default_operator"),
    ("analyzer", "analyzer"),
    ("analyze_wildcard", "analyze_wildcard"),
    ("lenient", "lenient"),
];

/// `q` and the parameters that shape its query.
pub(crate) const PARAMS: &[&str] = &[
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
];

/// Whether `param` is `q` or one of the parameters that shape its query.
fn is_query_param(param: &str) -> bool {
    PARAMS.contains(&param)
}

/// `allowed` without those of the parameters that nothing reads: what shapes `q` is known only beside it, and none of
/// them, `q` included, where `replaced` by a body.
pub(crate) fn known<'a>(
    query: &[(String, String)],
    allowed: &[&'a str],
    replaced: bool,
) -> Vec<&'a str> {
    let asks = params::last(query, "q").is_some();
    allowed
        .iter()
        .copied()
        .filter(|name| !is_query_param(name) || !replaced && (asks || *name == "q"))
        .collect()
}

/// Returns the body with its query replaced by the `q` parameter's `query_string`, or the body unchanged without `q`.
pub(crate) fn apply(query: &[(String, String)], body: Bytes) -> Result<Bytes, OpenSearchError> {
    let Some(text) = params::last(query, "q") else {
        return Ok(body);
    };
    let mut source = if body.iter().all(u8::is_ascii_whitespace) {
        Map::new()
    } else {
        match serde_json::from_slice(&body) {
            Ok(Value::Object(map)) => map,
            _ => return Ok(body),
        }
    };
    let mut options = Map::new();
    options.insert("query".into(), Value::String(text.to_owned()));
    for (param, option) in OPTIONS {
        if let Some(value) = params::last(query, param) {
            options.insert((*option).into(), flag(option, value));
        }
    }
    let mut wrapped = Map::new();
    wrapped.insert("query_string".into(), Value::Object(options));
    source.insert("query".into(), Value::Object(wrapped));
    serde_json::to_vec(&source)
        .map(Bytes::from)
        .map_err(|error| OpenSearchError::illegal_argument(error.to_string()))
}

/// The JSON value of one option: booleans for the flags, strings otherwise.
fn flag(option: &str, value: &str) -> Value {
    match (option, value) {
        ("analyze_wildcard" | "lenient", "true") => Value::Bool(true),
        ("analyze_wildcard" | "lenient", "false") => Value::Bool(false),
        _ => Value::String(value.to_owned()),
    }
}
