//! `expand_wildcards` (ADRs 0110 and 0207): before anything reads the path of a request, the permission check included,
//! the states that the request asks for are written into the wildcards of its index expression ([`States::mark`]).

use axum::{
    Router,
    extract::{Query, Request},
    http::Uri,
    middleware,
};
use edgewit_core::{
    catalog::{States, with_hidden},
    error::IndexError,
};
use serde_json::{Map, Value};

use crate::params::{self, EXPAND_WILDCARDS};

/// The endpoints that take an index expression before them, or none for every index.
const ON_EVERY_INDEX: &[&str] = &[
    "_mapping",
    "_settings",
    "_stats",
    "_recovery",
    "_field_caps",
    "_validate",
    "_refresh",
    "_flush",
    "_forcemerge",
    "_cache",
];

/// `router` behind this module.
pub fn layer(router: Router) -> Router {
    Router::new()
        .fallback_service(router)
        .layer(middleware::map_request(expand))
}

async fn expand(mut request: Request) -> Request {
    if let Some(uri) = expanded(request.uri()) {
        *request.uri_mut() = uri;
    }
    request
}

/// `uri` with wildcards that reach the states it asks for. An invalid `expand_wildcards` is refused where the
/// parameters are checked ([`params::check`]).
fn expanded(uri: &Uri) -> Option<Uri> {
    let Query(query) = Query::<Vec<(String, String)>>::try_from_uri(uri).ok()?;
    let states = States::parse(params::last(&query, EXPAND_WILDCARDS)?).ok()?;
    let mut segments: Vec<&str> = uri.path().strip_prefix('/')?.split('/').collect();
    let at = expression_at(&segments)?;
    if segments
        .get(at)
        .is_none_or(|segment| segment.starts_with('_') && *segment != "_all")
    {
        segments.insert(at, "_all");
    }
    let expr = states.mark(&segments[at].replace("%2A", "*").replace("%2a", "*"));
    segments[at] = &expr;
    let query = uri.query().unwrap_or_default();
    format!("/{}?{query}", segments.join("/")).parse().ok()
}

/// Where in a path the index expression is, or goes when there is none; `None` when the path takes none.
fn expression_at(segments: &[&str]) -> Option<usize> {
    match segments {
        ["_cat", "indices", ..] | ["_cluster", "health", _] | ["_resolve", "index", _] => Some(2),
        ["_cluster", "state", _, _] => Some(3),
        ["_all", ..] | ["_search" | "_count"] => Some(0),
        [first, ..] if ON_EVERY_INDEX.contains(first) => Some(0),
        [first, ..] if !first.is_empty() && !first.starts_with('_') => Some(0),
        _ => None,
    }
}

/// `expr` as a request whose wildcards reach hidden indices by default reads it: `query` can say otherwise, and then
/// the path says it already.
#[must_use]
pub fn hidden_by_default(query: &[(String, String)], expr: String) -> String {
    match params::last(query, EXPAND_WILDCARDS) {
        Some(_) => expr,
        None => with_hidden(&expr),
    }
}

/// `expr` as a request whose wildcards reach only open indices by default reads it, as [`hidden_by_default`].
#[must_use]
pub fn open_by_default(query: &[(String, String)], expr: &str) -> String {
    match params::last(query, EXPAND_WILDCARDS) {
        Some(_) => expr.to_owned(),
        None => States::OPEN.mark(expr),
    }
}

/// `index`, the indices a `_msearch` header names, with wildcards that reach the states its `expand_wildcards` (a
/// string or a list) asks for.
///
/// # Errors
///
/// A 400 for an unknown state.
pub fn in_header(header: &Map<String, Value>, index: String) -> Result<String, IndexError> {
    let states = match header.get(EXPAND_WILDCARDS) {
        Some(Value::String(states)) => states.clone(),
        Some(Value::Array(states)) => states
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => return Ok(index),
    };
    Ok(States::parse(&states)?.mark(&index))
}

#[cfg(test)]
mod tests;
