//! The path of a request as OpenSearch reads it.

use axum::http::{Uri, uri::PathAndQuery};

/// `uri` without the slashes its path ends with, which OpenSearch passes over (`GET /logs/`). `None` when there is
/// none to leave out.
pub(super) fn trimmed(uri: &Uri) -> Option<Uri> {
    let path = uri.path().trim_end_matches('/');
    if path.len() == uri.path().len() || uri.path() == "/" {
        return None;
    }
    let path = if path.is_empty() { "/" } else { path };
    let query = uri.query().map(|query| format!("?{query}"));
    let mut parts = uri.clone().into_parts();
    let whole = format!("{path}{}", query.unwrap_or_default());
    parts.path_and_query = Some(PathAndQuery::try_from(whole).ok()?);
    Uri::from_parts(parts).ok()
}

#[cfg(test)]
mod tests;
