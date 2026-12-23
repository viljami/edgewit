//! `GET|POST [/{index}]/_msearch` (T-152): several searches in one request, as newline-delimited JSON pairs of a
//! header (`index` and search options) and a `_search` body. Each search answers on its own, with its `status`; a
//! body that does not parse fails the whole request, as in OpenSearch. Each search applies the user's document- and
//! field-level security, as `_search` does.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/multi-search/>

use std::{sync::Arc, time::Instant};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    breaker::{self, Held},
    engine::Engine,
    error::IndexError,
    search,
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    params, render,
    search::{Searched, answer, searching, timeout},
    security::{Caller, restrictions::Reader},
    state::AppState,
};

/// The URL parameters `_msearch` takes; they change nothing on one node.
const PARAMS: &[&str] = &[
    "max_concurrent_searches",
    "max_concurrent_shard_requests",
    "pre_filter_shard_size",
    "rest_total_hits_as_int",
    "typed_keys",
    "search_type",
    "ccs_minimize_roundtrips",
];

/// The header keys OpenSearch accepts; only `index`, `routing` (ADR 0097) and `expand_wildcards` (ADR 0110)
/// change anything here.
const HEADER_KEYS: &[&str] = &[
    "index",
    "indices",
    "search_type",
    "preference",
    "routing",
    "request_cache",
    "allow_no_indices",
    "expand_wildcards",
    "ignore_unavailable",
    "ignore_throttled",
    "allow_partial_search_results",
    "ccs_minimize_roundtrips",
    "cancel_after_time_interval",
    "phase_took",
];

/// One search: the indices it names, its parsed request, and its body as sent.
struct Item {
    index: String,
    parsed: search::request::SearchRequest,
    raw: Bytes,
    /// The header's custom `routing`: only its shards are searched.
    routing: Option<String>,
}

/// The header's indices (a name, an expression, or an array of them; `default` when it names none) and its custom
/// `routing`.
fn header_index(line: &str, default: &str) -> Result<(String, Option<String>), IndexError> {
    let header: Value = if line.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(line)
            .map_err(|err| IndexError::parse(format!("Failed to parse header: {err}")))?
    };
    let Some(header) = header.as_object() else {
        return Err(IndexError::illegal_argument("the header must be an object"));
    };
    if let Some(key) = header
        .keys()
        .find(|key| !HEADER_KEYS.contains(&key.as_str()))
    {
        return Err(IndexError::illegal_argument(format!(
            "key [{key}] is not supported in the metadata section"
        )));
    }
    let routing = header
        .get("routing")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let given = header.get("index").or_else(|| header.get("indices"));
    let index = match given {
        Some(Value::String(name)) => name.clone(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => default.to_owned(),
    };
    Ok((crate::wildcards::in_header(header, index)?, routing))
}

/// Splits the body into header and body pairs; a header without a body is dropped, as OpenSearch does.
fn items(body: &[u8], default: &str) -> Result<Vec<Item>, IndexError> {
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Err(IndexError::parse(
            "request body or source parameter is required",
        ));
    }
    if !text.ends_with('\n') {
        return Err(IndexError::illegal_argument(
            "The msearch request must be terminated by a newline [\n]",
        ));
    }
    let lines: Vec<&str> = text.lines().collect();
    lines
        .chunks_exact(2)
        .map(|pair| {
            let (index, routing) = header_index(pair[0], default)?;
            let node = search::request::body(pair[1].as_bytes())?;
            let mut parsed = search::request::search(node.as_ref(), None, None)?;
            let raw = Bytes::copy_from_slice(pair[1].as_bytes());
            let raw = timeout::or_default(&mut parsed, raw);
            Ok(Item {
                index,
                parsed,
                raw,
                routing,
            })
        })
        .collect()
}

async fn run(
    engine: Arc<Engine>,
    cluster: Option<Arc<crate::cluster::Cluster>>,
    reader: Reader,
    index: &str,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let started = Instant::now();
    let items = items(body, index).map_err(OpenSearchError::from)?;
    if let Some(cluster) = cluster {
        let mut held = Vec::new();
        let mut responses = Vec::with_capacity(items.len());
        for item in items {
            let one = Instant::now();
            let answer = if crate::cluster::ccs::names_remote(&cluster, &item.index) {
                let ask = crate::cluster::ccs::ask(&item.index, &item.raw, None, None, false);
                crate::cluster::ccs::search(&cluster, &engine, ask, item.parsed, reader.user())
                    .await
            } else {
                crate::cluster::search::answer(
                    (&cluster, &engine, &reader),
                    &item.index,
                    item.parsed,
                    &item.raw,
                    None,
                    crate::preference::Preference {
                        routing: item.routing,
                        ..crate::preference::Preference::default()
                    },
                )
                .await
            };
            responses.push(match answer {
                Ok(answer) => kept(answer, one, &mut held),
                Err(response) => crate::cluster::search::error_body(response).await,
            });
        }
        let body = json!({"took": millis(started), "responses": responses});
        return Ok(render::json(&body, pretty));
    }
    let count = items.len();
    let (responses, _held) = searching(move || {
        let mut held = Vec::new();
        let responses = items
            .into_iter()
            .map(|mut item| {
                let one = Instant::now();
                let searched = Searched {
                    index: &item.index,
                    reader: &reader,
                    only: &crate::preference::Only {
                        routing: item.routing.clone(),
                        ..crate::preference::Only::default()
                    },
                };
                match answer(&engine, &searched, &mut item.parsed, &item.raw, None) {
                    Ok(answer) => kept(answer, one, &mut held),
                    Err(err) => OpenSearchError::from(err).body(),
                }
            })
            .collect::<Vec<Value>>();
        Ok((responses, held))
    })
    .await
    // The searches run one after another in one place of the pool, so they are refused together.
    .unwrap_or_else(|refused| (vec![refused.body(); count], Vec::new()));
    let body = json!({"took": millis(started), "responses": responses});
    Ok(render::json(&body, pretty))
}

/// The `answer` of a search that started at `started`, which counts in `held` until all are sent; the refusal when there
/// is no memory for it. The search itself no longer counts.
fn kept(mut answer: Value, started: Instant, held: &mut Vec<Held>) -> Value {
    match breaker::hold(breaker::size_sent(&answer), "msearch") {
        Ok(own) => {
            held.push(own);
            answer["took"] = json!(millis(started));
            answer["status"] = json!(200);
            answer
        }
        Err(refused) => OpenSearchError::from(refused).body(),
    }
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Handles `POST /_msearch`.
///
/// # Errors
///
/// 400 for an unknown parameter, header key, or a body that does not parse.
#[utoipa::path(
    post,
    path = "/_msearch",
    responses((status = 200, description = "`responses`: each search's answer and `status`."))
)]
pub async fn post_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(
        state.engine,
        state.cluster,
        reader,
        "_all",
        &uri,
        &query,
        &body,
    )
    .await
}

/// Handles `GET /_msearch`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_msearch`.
#[utoipa::path(
    get,
    path = "/_msearch",
    responses((status = 200, description = "`responses`: each search's answer and `status`."))
)]
pub async fn get_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(
        state.engine,
        state.cluster,
        reader,
        "_all",
        &uri,
        &query,
        &body,
    )
    .await
}

/// Handles `POST /{index}/_msearch`: `{index}` is the default for headers that name none.
///
/// # Errors
///
/// As `POST /_msearch`.
#[utoipa::path(
    post,
    path = "/{index}/_msearch",
    params(("index" = String, Path, description = "The default index expression.")),
    responses((status = 200, description = "`responses`: each search's answer and `status`."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(
        state.engine,
        state.cluster,
        reader,
        &index,
        &uri,
        &query,
        &body,
    )
    .await
}

/// Handles `GET /{index}/_msearch`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_msearch`.
#[utoipa::path(
    get,
    path = "/{index}/_msearch",
    params(("index" = String, Path, description = "The default index expression.")),
    responses((status = 200, description = "`responses`: each search's answer and `status`."))
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(
        state.engine,
        state.cluster,
        reader,
        &index,
        &uri,
        &query,
        &body,
    )
    .await
}
