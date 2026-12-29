//! `request_cache` of a search, for the nodes that search for it (ADR 0466): in a header, which a node of an earlier version
//! passes over, because what nodes send each other in the body is read by position.

use axum::http::{HeaderMap, HeaderName, HeaderValue};

const HEADER: HeaderName = HeaderName::from_static("x-edgewit-request-cache");

/// Says in `headers` what a search asks for, when it does.
pub(super) fn write(kept: Option<bool>, headers: &mut HeaderMap) {
    if let Some(kept) = kept {
        let kept = if kept { "true" } else { "false" };
        headers.insert(HEADER, HeaderValue::from_static(kept));
    }
}

/// What the search asks for that came with `headers`.
pub(super) fn read(headers: &HeaderMap) -> Option<bool> {
    headers.get(HEADER).map(|kept| kept == "true")
}

#[cfg(test)]
mod tests;
