//! Errors as one text, for the tests that hold them against OpenSearch's.

use serde_json::{Value, json};

use super::IndexError;

/// The error with all that it stands for and that caused it.
#[must_use]
pub fn told(error: &IndexError) -> String {
    let detail = error.detail.as_deref();
    let at = detail
        .and_then(|detail| detail.position)
        .map(|pos| format!("@{}:{}", pos.line, pos.col))
        .unwrap_or_default();
    let mut told = format!("{}{at} {}", error.kind.as_str(), error.reason);
    for other in detail.iter().flat_map(|detail| &detail.suppressed) {
        told.push_str(" + ");
        told.push_str(&self::told(other));
    }
    let cause = detail.and_then(|detail| detail.caused_by.as_ref().or(detail.cause.as_ref()));
    if let Some(cause) = cause {
        told.push_str(" <- ");
        told.push_str(&self::told(cause));
    }
    told
}

/// What the lists of OpenSearch's answers have of `error`: its type and reason, its cause and its place.
#[must_use]
pub fn listed(error: &IndexError) -> Value {
    let mut told = json!({"type": error.kind.as_str(), "reason": error.reason});
    let detail = error.detail.as_deref();
    if let Some(cause) =
        detail.and_then(|detail| detail.caused_by.as_ref().or(detail.cause.as_ref()))
    {
        told["cause"] = json!(cause.reason);
    }
    if let Some(at) = detail.and_then(|detail| detail.position) {
        told["at"] = json!([at.line, at.col]);
    }
    told
}
