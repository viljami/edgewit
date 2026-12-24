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
    search::{Searched, accepted, answer, options, search_type, searching, timeout},
    security::{Caller, restrictions::Reader},
    state::AppState,
};

pub(crate) mod header;

/// The URL parameters `_msearch` takes.
pub(crate) const PARAMS: &[&str] = &[
    "max_concurrent_searches",
    "max_concurrent_shard_requests",
    "pre_filter_shard_size",
    "rest_total_hits_as_int",
    "typed_keys",
    "search_type",
    "ccs_minimize_roundtrips",
];

/// One search: the indices it names, its parsed request, and its body as sent.
struct Item {
    index: String,
    parsed: search::request::SearchRequest,
    raw: Bytes,
    /// The header's custom `routing`: only its shards are searched.
    routing: Option<String>,
    /// The header's index options.
    options: Vec<(String, String)>,
}

/// The header and body pairs of a request; a header without a body is dropped, as OpenSearch does.
///
/// # Errors
///
/// 400 for a body that is empty or does not end with a newline.
pub(crate) fn pairs(text: &str) -> Result<Vec<(&str, &str)>, IndexError> {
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
    let mut lines = text.lines();
    Ok(std::iter::from_fn(|| lines.next().zip(lines.next())).collect())
}

/// The searches in `body`, those without an index on `default`, and as the URL's `query` says for all of them.
fn items(
    body: &[u8],
    default: &str,
    query: &[(String, String)],
) -> Result<Vec<Item>, OpenSearchError> {
    let as_int = options::total_as_int(query)?;
    let names = params::boolean(query, "typed_keys")?.into();
    let every = params::last(query, "search_type");
    search_type(every)?;
    pairs(&String::from_utf8_lossy(body))?
        .into_iter()
        .map(|(line, body)| {
            let header = header::read(line, default)?;
            let raw = Bytes::copy_from_slice(body.as_bytes());
            let raw = if as_int {
                options::whole_total(raw)?
            } else {
                raw
            };
            let node = search::request::body(&raw)?;
            let mut parsed = search::request::search(node.as_ref(), None, None)?;
            parsed.names = names;
            parsed.dfs = search_type(header.search_type.as_deref().or(every))?;
            let raw = timeout::or_default(&mut parsed, raw);
            Ok(Item {
                index: header.index,
                parsed,
                raw,
                routing: header.routing,
                options: header.options,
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
    accepted::check(query)?;
    let pretty = render::is_pretty(query)?;
    let started = Instant::now();
    let items = items(body, index, query)?;
    let as_int = options::total_as_int(query)?;
    let done = |mut responses: Vec<Value>| {
        if as_int {
            responses.iter_mut().for_each(options::plain_total);
        }
        let body = json!({"took": millis(started), "responses": responses});
        Ok(render::json(&body, pretty))
    };
    if let Some(cluster) = cluster {
        let mut held = Vec::new();
        let mut responses = Vec::with_capacity(items.len());
        for item in items {
            let one = Instant::now();
            let is_remote = crate::cluster::ccs::names_remote(&cluster, &item.index);
            let index = if is_remote {
                Ok(Some(item.index))
            } else {
                options::available(&engine, &item.options, &item.index)
            };
            let index = match index {
                Ok(Some(index)) => index,
                Ok(None) => {
                    responses.push(kept(options::nothing(), one, &mut held));
                    continue;
                }
                Err(refused) => {
                    responses.push(refused.body());
                    continue;
                }
            };
            let answer = if is_remote {
                let ask = crate::cluster::ccs::ask(&index, &item.raw, item.parsed.dfs);
                crate::cluster::ccs::search(&cluster, &engine, ask, item.parsed, reader.user())
                    .await
            } else {
                crate::cluster::search::answer(
                    (&cluster, &engine, &reader),
                    &index,
                    item.parsed,
                    &item.raw,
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
        return done(responses);
    }
    let count = items.len();
    let (responses, _held) = searching(move || {
        let mut held = Vec::new();
        let responses = items
            .into_iter()
            .map(|mut item| {
                let one = Instant::now();
                let index = match options::available(&engine, &item.options, &item.index) {
                    Ok(Some(index)) => index,
                    Ok(None) => return kept(options::nothing(), one, &mut held),
                    Err(refused) => return refused.body(),
                };
                let searched = Searched {
                    index: &index,
                    reader: &reader,
                    only: &crate::preference::Only {
                        routing: item.routing.clone(),
                        ..crate::preference::Only::default()
                    },
                };
                match answer(&engine, &searched, &mut item.parsed, &item.raw) {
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
    done(responses)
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
