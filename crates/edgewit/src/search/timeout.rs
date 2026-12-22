//! `timeout` (ADR 0115) from the URL or, when a search gives none, from `search.default_search_timeout`. Either goes into
//! the body, where every node of a cluster reads it.

use std::{
    sync::{PoisonError, RwLock},
    time::Duration,
};

use axum::body::Bytes;
use edgewit_core::{search::request::SearchRequest, units};
use serde_json::Value;

use crate::{error::OpenSearchError, params};

/// The setting that limits searches without a `timeout` of their own.
pub(crate) const DEFAULT: &str = "search.default_search_timeout";

/// The setting's value, when it sets a limit: its text and what that means.
static LIMIT: RwLock<Option<(String, Duration)>> = RwLock::new(None);

/// Sets this node's `search.default_search_timeout`; `-1` sets no limit.
pub(crate) fn set_default(text: Option<String>) {
    let limit = text.and_then(|text| {
        let limit = units::time_value(DEFAULT, &text).ok()??;
        Some((text, limit))
    });
    *LIMIT.write().unwrap_or_else(PoisonError::into_inner) = limit;
}

/// `body` with the URL's `timeout`, which replaces its own.
///
/// # Errors
///
/// A 400 for a `timeout` that is not a time value.
pub(super) fn from_url(query: &[(String, String)], body: Bytes) -> Result<Bytes, OpenSearchError> {
    params::time_value(query, "timeout")?;
    Ok(match params::last(query, "timeout") {
        Some(timeout) => with(&body, "timeout", &timeout.into()).into(),
        None => body,
    })
}

/// Gives `parsed`, sent as `body`, the node's default timeout when it has none of its own.
pub(crate) fn or_default(parsed: &mut SearchRequest, body: Bytes) -> Bytes {
    if parsed.timeout.is_some() {
        return body;
    }
    let limit = LIMIT.read().unwrap_or_else(PoisonError::into_inner);
    let Some((text, limit)) = &*limit else {
        return body;
    };
    parsed.timeout = Some(*limit);
    with(&body, "timeout", &text.as_str().into()).into()
}

/// `body` with `name` as its last key, which wins over one before it. The rest stays as it was sent, so an error
/// still names the line and column the client knows; so does a body that is not an object.
pub(crate) fn with(body: &[u8], name: &str, value: &Value) -> Vec<u8> {
    let sent = body.trim_ascii_end();
    if sent.is_empty() {
        return format!("{{\"{name}\":{value}}}").into_bytes();
    }
    let Some(open) = sent.strip_suffix(b"}") else {
        return body.to_vec();
    };
    let comma = if open.trim_ascii_end().ends_with(b"{") {
        ""
    } else {
        ","
    };
    [open, format!("{comma}\"{name}\":{value}}}").as_bytes()].concat()
}

#[cfg(test)]
mod tests;
