//! URL parameters of `_search` that OpenSearch Dashboards sends with every search: `_source` and its include and
//! exclude lists, `rest_total_hits_as_int`, `track_total_hits`, `timeout` ([`super::timeout`]), and the index options
//! `ignore_unavailable`, `allow_no_indices` and `expand_wildcards`, and `ignore_throttled` (accepted: Edgewit has no
//! frozen indices). Those that say what a body says too are in [`super::in_body`].

use axum::{body::Bytes, http::Uri, response::Response};
use edgewit_core::engine::Engine;
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    index_options::{self, Closed},
    params, render,
};

/// The parameters this module reads.
pub(super) const PARAMS: &[&str] = &[
    "_source",
    "_source_includes",
    "_source_excludes",
    "timeout",
    "rest_total_hits_as_int",
    "track_total_hits",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
    "ignore_throttled",
];

/// Checks that `query` has no parameter besides `own`, those of this module and of the ones it calls.
///
/// # Errors
///
/// OpenSearch's 400 that names the others.
pub(super) fn check(uri: &Uri, query: &[(String, String)], own: &[&str]) -> Result<(), Response> {
    let accepted = [own, PARAMS, super::in_body::PARAMS, &[super::whole::PARAM]].concat();
    Ok(params::check(uri, query, &accepted)?)
}

/// Whether `hits.total` is a plain number, as before OpenSearch 7.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub(super) fn total_as_int(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    Ok(params::boolean(query, "rest_total_hits_as_int")?.unwrap_or(false))
}

/// `body` with what the URL says in its place: `q`, `track_total_hits` (exact for a total `as_int` and in a
/// scroll), `timeout` and those of [`super::in_body`].
///
/// # Errors
///
/// A 400 for a value one of them does not take.
pub(super) fn with_url(
    query: &[(String, String)],
    as_int: bool,
    body: Bytes,
) -> Result<Bytes, OpenSearchError> {
    let body = super::url_query::apply(query, body)?;
    let body = track_total_hits(query, as_int, body)?;
    let body = super::in_body::apply(query, body)?;
    super::timeout::from_url(query, body)
}

/// The body with `track_total_hits` from the URL, and `true` when `as_int` asks for an exact number, as OpenSearch
/// sets it, or when `scroll` opens one and the body does not say.
///
/// # Errors
///
/// A 400 for a `track_total_hits` that is neither a boolean nor a number.
fn track_total_hits(
    query: &[(String, String)],
    as_int: bool,
    body: Bytes,
) -> Result<Bytes, OpenSearchError> {
    let from_url = params::last(query, "track_total_hits")
        .map(|value| match value {
            "" | "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            number => number.parse::<u64>().map(Value::from).map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "Failed to parse value [{number}] for parameter [track_total_hits]"
                ))
            }),
        })
        .transpose()?;
    let value = match (from_url, as_int) {
        (Some(value), _) => value,
        (None, true) => Value::Bool(true),
        (None, false) if params::last(query, "scroll").is_some() => return Ok(exact(body)),
        (None, false) => return Ok(body),
    };
    let mut source = if body.iter().all(u8::is_ascii_whitespace) {
        Map::new()
    } else {
        match serde_json::from_slice(&body) {
            Ok(Value::Object(map)) => map,
            _ => return Ok(body),
        }
    };
    source.insert("track_total_hits".into(), value);
    serde_json::to_vec(&source)
        .map(Bytes::from)
        .map_err(|error| OpenSearchError::illegal_argument(error.to_string()))
}

/// A scroll's `body` with an exact total, unless it says how to count.
fn exact(body: Bytes) -> Bytes {
    let says = serde_json::from_slice::<Map<String, Value>>(&body)
        .is_ok_and(|source| source.contains_key("track_total_hits"));
    if says {
        body
    } else {
        super::timeout::with(&body, "track_total_hits", &Value::Bool(true)).into()
    }
}

/// The URL's `_source`, `_source_includes` and `_source_excludes`, which replace the body's `_source`, as in
/// OpenSearch; `None` without them.
///
/// # Errors
///
/// A 400 for a `_source` OpenSearch refuses.
pub(super) fn source(
    query: &[(String, String)],
) -> Result<Option<edgewit_core::search::source::SourceFilter>, OpenSearchError> {
    if !["_source", "_source_includes", "_source_excludes"]
        .iter()
        .any(|name| params::last(query, name).is_some())
    {
        return Ok(None);
    }
    Ok(Some(crate::mget::url_source(query)?))
}

/// `hits.total` as a plain number.
pub(super) fn plain_total(body: &mut Value) {
    if let Some(total) = body.pointer_mut("/hits/total")
        && let Some(value) = total.get("value").cloned()
    {
        *total = value;
    }
}

/// [`index_options::available`] for a search, which also takes `ignore_throttled`.
///
/// # Errors
///
/// Those of [`index_options::available`], and a 400 for an `ignore_throttled` that is not a boolean.
pub(super) fn available(
    engine: &Engine,
    query: &[(String, String)],
    expr: &str,
) -> Result<Option<String>, OpenSearchError> {
    index_options::flag(query, "ignore_throttled")?;
    index_options::available(engine.catalog(), query, expr, Closed::LeftOut)
}

/// The answer of a search whose expression names no available index.
pub fn no_indices(as_int: bool, pretty: bool) -> Response {
    let nothing = edgewit_core::search::SearchResult {
        total: Some((0, true)),
        max_score: Some(json!(0.0)),
        hits: Vec::new(),
        shards: 0,
        aggregations: None,
        suggest: None,
        profile: None,
        timed_out: false,
        terminated_early: None,
    };
    let mut body = super::render_result(nothing);
    if as_int {
        plain_total(&mut body);
    }
    render::json(&body, pretty)
}
