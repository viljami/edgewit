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
    params,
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
    let accepted = [
        own,
        PARAMS,
        super::in_body::PARAMS,
        super::accepted::PARAMS,
        &[
            super::whole::PARAM,
            super::cancel::PARAM,
            super::phases::PARAM,
            super::suggest_url::FIELD,
        ],
        super::suggest_url::params(query),
    ]
    .concat();
    let known = super::url_query::known(query, &accepted, false);
    Ok(params::check(uri, query, &known)?)
}

/// Whether `hits.total` is a plain number, as before OpenSearch 7.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub(crate) fn total_as_int(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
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
    let body = super::suggest_url::apply(query, body)?;
    super::timeout::from_url(query, body)
}

/// The body with `track_total_hits` from the URL. A total `as_int` is exact, and so is that of a scroll, unless the
/// request says how to count.
///
/// # Errors
///
/// A 400 for a `track_total_hits` that is neither a boolean nor a number, and for one that counts up to a number when the
/// total is `as_int`.
fn track_total_hits(
    query: &[(String, String)],
    as_int: bool,
    body: Bytes,
) -> Result<Bytes, OpenSearchError> {
    let from_url = match params::last(query, "track_total_hits") {
        Some("true") => Some(Value::Bool(true)),
        Some("false") => Some(Value::Bool(false)),
        _ => params::int(query, "track_total_hits")?.map(Value::from),
    };
    let body = match from_url {
        Some(value) => super::timeout::with(&body, "track_total_hits", &value).into(),
        None => body,
    };
    if as_int {
        return whole_total(body);
    }
    let is_scroll = params::last(query, "scroll").is_some();
    Ok(if is_scroll { exact(body) } else { body })
}

/// The `body` of a search whose `hits.total` is a plain number, which is an exact one.
///
/// # Errors
///
/// A 400 when it counts up to a number.
pub(crate) fn whole_total(body: Bytes) -> Result<Bytes, OpenSearchError> {
    let source = serde_json::from_slice::<Map<String, Value>>(&body).unwrap_or_default();
    match source.get("track_total_hits").and_then(Value::as_i64) {
        Some(limit) if (0..i64::from(i32::MAX)).contains(&limit) => {
            Err(OpenSearchError::illegal_argument(format!(
                "[rest_total_hits_as_int] cannot be used if the tracking of total hits is not accurate, got {limit}"
            )))
        }
        _ => Ok(exact(body)),
    }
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
    Ok(Some(crate::documents::wanted::url_source(query)?))
}

/// `hits.total` as a plain number: -1 when nobody counted.
pub(crate) fn plain_total(body: &mut Value) {
    if let Some(Value::Object(hits)) = body.get_mut("hits") {
        let total = hits.get("total").and_then(|total| total.get("value"));
        let total = total.cloned().unwrap_or_else(|| json!(-1));
        hits.insert("total".into(), total);
    }
}

/// [`index_options::available`] for a search, which also takes `ignore_throttled`.
///
/// # Errors
///
/// Those of [`index_options::available`], and a 400 for an `ignore_throttled` that is not a boolean.
pub(crate) fn available(
    engine: &Engine,
    query: &[(String, String)],
    expr: &str,
) -> Result<Option<String>, OpenSearchError> {
    index_options::flag(query, "ignore_throttled")?;
    index_options::available(engine.catalog(), query, expr, Closed::LeftOut)
}

/// The answer of a search whose expression names no available index, without `took`.
pub(crate) fn nothing() -> Value {
    super::render_result(edgewit_core::search::SearchResult {
        total: Some((0, true)),
        max_score: Some(json!(0.0)),
        ..edgewit_core::search::SearchResult::default()
    })
}
