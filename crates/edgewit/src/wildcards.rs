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

use crate::params::{self, EXPAND_WILDCARDS};

/// The endpoints that take an index expression before them, or none for every index.
const ON_EVERY_INDEX: &[&str] = &[
    "_mapping",
    "_settings",
    "_stats",
    "_recovery",
    "_search_shards",
    "_segments",
    "_shard_stores",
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
    placed(uri, expression_at, |expr| {
        states.mark(&expr.replace("%2A", "*").replace("%2a", "*"))
    })
}

/// `uri` on the indices `expression` instead. `None` when its path takes none, or gets too long for a URI.
pub(crate) fn on(uri: &Uri, expression: &str) -> Option<Uri> {
    let encoded = crate::sm_jobs::encode(expression)
        .replace("%2C", ",")
        .replace("%2A", "*");
    let at = |segments: &[&str]| {
        expression_at(segments).or(match segments {
            ["_alias" | "_aliases" | "_rank_eval", ..] | ["_search", "template"] => Some(0),
            ["_cat", "shards" | "count", ..] | ["_list", "shards", ..] => Some(2),
            _ => None,
        })
    };
    placed(uri, at, |_| encoded)
}

/// `uri` with what `change` makes of the index expression that `at` finds in its path, or of `_all`.
fn placed(
    uri: &Uri,
    at: impl FnOnce(&[&str]) -> Option<usize>,
    change: impl FnOnce(&str) -> String,
) -> Option<Uri> {
    let mut segments: Vec<&str> = uri.path().strip_prefix('/')?.split('/').collect();
    let at = at(&segments)?;
    if segments
        .get(at)
        .is_none_or(|segment| segment.starts_with('_') && *segment != "_all")
    {
        segments.insert(at, "_all");
    }
    let expr = change(segments[at]);
    segments[at] = &expr;
    let query = uri.query().map(|query| format!("?{query}"));
    let query = query.unwrap_or_default();
    format!("/{}{query}", segments.join("/")).parse().ok()
}

/// Where in a path the index expression is, or goes when there is none; `None` when the path takes none.
fn expression_at(segments: &[&str]) -> Option<usize> {
    match segments {
        ["_cat" | "_list", "indices", ..]
        | ["_cluster", "health", _]
        | ["_resolve", "index", _] => Some(2),
        ["_cluster", "state", _, _] => Some(3),
        ["_all", ..] | ["_search" | "_count"] | ["_plugins", "_asynchronous_search"] => Some(0),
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

/// `index`, with wildcards that reach the states that `states`, an `expand_wildcards`, asks for.
///
/// # Errors
///
/// A 400 for an unknown state.
pub fn expanding(states: &str, index: &str) -> Result<String, IndexError> {
    Ok(States::parse(states)?.mark(index))
}

#[cfg(test)]
mod tests;
