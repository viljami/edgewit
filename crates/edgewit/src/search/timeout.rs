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
    put(parsed, &body, (text, *limit))
}

/// Gives `parsed`, sent as `body`, the timeout `limit`, whose text comes first.
pub(crate) fn put(
    parsed: &mut SearchRequest,
    body: &[u8],
    (text, limit): (&str, Duration),
) -> Bytes {
    parsed.timeout = Some(limit);
    with(body, "timeout", &text.into()).into()
}

/// `body` with `name` as its last key, and blanks for one of that name before it. The rest stays as it was sent, so an
/// error still names the line and column the client knows; so does a body that is not an object.
pub(crate) fn with(body: &[u8], name: &str, value: &Value) -> Vec<u8> {
    let blanked = without(body, name);
    let sent = blanked.trim_ascii_end();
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

/// `body`, a JSON object, with blanks for its first field called `name` and the comma beside it.
fn without(body: &[u8], name: &str) -> Vec<u8> {
    let mut left = body.to_vec();
    let quoted = format!("\"{name}\"");
    let (mut depth, mut is_text, mut is_escaped) = (0_usize, false, false);
    // Where the field that is being read starts, and the field that is looked for.
    let (mut start, mut found) = (0, None);
    for (at, &byte) in body.iter().enumerate() {
        if is_text {
            is_text = is_escaped || byte != b'"';
            is_escaped = !is_escaped && byte == b'\\';
            continue;
        }
        match byte {
            b'"' => is_text = true,
            b'{' | b'[' => {
                depth += 1;
                if depth == 1 {
                    start = at + 1;
                }
            }
            b'}' | b']' | b',' if depth == 1 => {
                let field = body[start..at].trim_ascii_start();
                let is_named = field
                    .strip_prefix(quoted.as_bytes())
                    .is_some_and(|rest| rest.trim_ascii_start().starts_with(b":"));
                if is_named {
                    // The last field has its comma before it, and any other one after it.
                    found = Some(match byte {
                        b',' => start..at + 1,
                        _ => start.saturating_sub(usize::from(body[start - 1] == b','))..at,
                    });
                    break;
                }
                start = at + 1;
                if byte != b',' {
                    break;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    for byte in &mut left[found.unwrap_or_default()] {
        if !matches!(byte, b'\n' | b'\r') {
            *byte = b' ';
        }
    }
    left
}

#[cfg(test)]
mod tests;
