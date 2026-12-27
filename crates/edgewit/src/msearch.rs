//! `GET|POST [/{index}]/_msearch` (T-152): several searches in one request, as newline-delimited JSON pairs of a
//! header (`index` and search options) and a `_search` body. Each search answers on its own, with its `status`; a
//! body that does not parse fails the whole request, as in OpenSearch. Each search applies the user's document- and
//! field-level security, as `_search` does.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/multi-search/>

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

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
    search, stop,
};
use edgewit_security::Subject;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::{
    cluster::{Cluster, ccs},
    error::OpenSearchError,
    node::Node,
    params,
    preference::{Only, Preference},
    render,
    search::{
        Searched, accepted, answer, cancel, options, phases,
        piped::{self, Asked, Piped},
        rolled_up, search_type, searching,
    },
    security::{Caller, restrictions::Reader},
    state::AppState,
    ubi::{self, Noted},
    workload::admission,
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
    /// Its search pipeline.
    piped: Option<Piped>,
    /// What it says about its user.
    noted: Option<Noted>,
    /// The header's custom `routing`: only its shards are searched.
    routing: Option<String>,
    /// The header's index options.
    options: Vec<(String, String)>,
    /// How long it may take before it fails.
    limit: Option<Duration>,
    /// Whether its answer says how long each phase took.
    phases: bool,
}

/// The header and body pairs of a request; a header without a body is dropped, as OpenSearch does.
///
/// # Errors
///
/// 400 for a body that is empty, does not end with a newline or has no search.
pub(crate) fn pairs(text: &str) -> Result<Vec<(&str, &str)>, IndexError> {
    if text.is_empty() {
        return Err(IndexError::parse(
            "request body or source parameter is required",
        ));
    }
    if !text.ends_with('\n') {
        return Err(IndexError::illegal_argument(
            "The msearch request must be terminated by a newline [\n]",
        ));
    }
    // As in OpenSearch, an empty line may come first.
    let mut lines = text.strip_prefix('\n').unwrap_or(text).lines();
    let pairs: Vec<_> = std::iter::from_fn(|| lines.next().zip(lines.next())).collect();
    if pairs.is_empty() {
        return Err(IndexError::validation("no requests added"));
    }
    Ok(pairs)
}

/// What holds for every search of a request.
struct Every<'a> {
    engine: &'a Engine,
    /// Who asks models, and on which node.
    by: (&'a Arc<Node>, Option<&'a Subject>),
    /// The index of a search that names none; `None` for all indices.
    default: Option<&'a str>,
    /// What the URL says.
    query: &'a [(String, String)],
}

/// The searches in `body`; the answer in place of one whose pipeline is not there, or fails.
async fn items(
    body: &[u8],
    every: &Every<'_>,
) -> Result<Vec<Result<Item, Value>>, OpenSearchError> {
    search_type(params::last(every.query, "search_type"))?;
    let body = String::from_utf8_lossy(body);
    let mut items = Vec::new();
    for pair in pairs(&body)? {
        items.push(item(pair, every).await?);
    }
    Ok(items)
}

async fn item(
    (line, body): (&str, &str),
    every: &Every<'_>,
) -> Result<Result<Item, Value>, OpenSearchError> {
    let &Every {
        engine,
        by,
        default,
        query,
    } = every;
    let header = header::read(line, default.unwrap_or("_all"))?;
    let raw = Bytes::copy_from_slice(body.as_bytes());
    let raw = if options::total_as_int(query)? {
        options::whole_total(raw)?
    } else {
        raw
    };
    let (own, raw) = piped::take(raw);
    let mut parsed = match piped::parse(&raw) {
        Err(error) if error.is_of_read() => {
            return Ok(Err(OpenSearchError::from(error).body()));
        }
        parsed => parsed?,
    };
    let (noted, raw) = ubi::take(&mut parsed, raw);
    let of_all = params::last(query, "search_type");
    let dfs = search_type(header.search_type.as_deref().or(of_all))?;
    let is_on_some = header.names_indices || default.is_some();
    let asked = Asked {
        named: None,
        own,
        index: is_on_some.then_some(header.index.as_str()),
        routing: header.routing.clone(),
    };
    let prepared = Box::pin(Piped::prepare((by.0, by.1), engine, asked, (parsed, raw))).await;
    let (piped, mut parsed, raw) = match prepared {
        Ok(prepared) => prepared,
        Err(refused) => return Ok(Err(refused.body())),
    };
    parsed.names = params::boolean(query, "typed_keys")?.into();
    parsed.dfs = dfs;
    if let Err(refused) = search::hybrid::check(&parsed) {
        return Ok(Err(OpenSearchError::from(refused).body()));
    }
    let joined = admission::joined(by.0);
    let raw = joined.time_out(&mut parsed, raw);
    let routing = match &piped {
        Some(piped) => piped.routing(),
        None => header.routing,
    };
    Ok(Ok(Item {
        index: header.index,
        parsed,
        raw,
        routing,
        options: header.options,
        limit: joined.limit(header.limit),
        phases: header.phases,
        piped,
        noted,
    }))
}

async fn run(
    state: AppState,
    reader: Reader,
    index: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    accepted::check(query)?;
    let pretty = render::is_pretty(query)?;
    let started = Instant::now();
    let AppState {
        engine,
        cluster,
        node,
        ..
    } = state;
    let every = Every {
        engine: &engine,
        by: (&node, reader.subject()),
        default: index,
        query,
    };
    let items = items(body, &every).await?;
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
            responses.push(match item {
                Ok(item) => one_of((&cluster, &engine, &node), &reader, item, &mut held).await,
                Err(refused) => refused,
            });
        }
        return done(responses);
    }
    let count = items.len();
    let handle = Handle::current();
    let joined = admission::joined(&node);
    let searched = searching(move || {
        let mut held = Vec::new();
        let responses = items
            .into_iter()
            .map(|item| {
                let one = Instant::now();
                let mut item = match item {
                    Ok(item) => item,
                    Err(refused) => return refused,
                };
                let index = match options::available(&engine, &item.options, &item.index) {
                    Ok(Some(index)) => index,
                    Ok(None) => return kept(options::nothing(), (one, item.phases), &mut held),
                    Err(refused) => return refused.body(),
                };
                let searched = Searched {
                    index: &index,
                    reader: &reader,
                    only: &Only {
                        routing: item.routing.clone(),
                        ..Only::default()
                    },
                };
                let (found, stopped) = stop::within(item.limit, || {
                    rolled_up::rewrite(&engine, &index, &mut item.parsed, &item.raw)?;
                    answer(&engine, &searched, &mut item.parsed, &item.raw)
                });
                // Its own `timeout` may have stopped it before.
                let expired = item
                    .limit
                    .filter(|limit| stopped && one.elapsed() >= *limit);
                if let Some(limit) = expired {
                    return OpenSearchError::from(cancel::expired(limit, &index)).body();
                }
                match found {
                    Ok(answer) => {
                        let done = (item.piped.as_ref(), item.noted.take());
                        let by = (&engine, &node, reader.subject());
                        match handle.block_on(finished(answer, done, by)) {
                            Ok(answer) => kept(answer, (one, item.phases), &mut held),
                            Err(refused) => refused,
                        }
                    }
                    Err(err) => OpenSearchError::from(err).body(),
                }
            })
            .collect::<Vec<Value>>();
        Ok((responses, held))
    });
    // The searches run one after another in one place of the pool, so they are refused together.
    let (responses, _held) = joined
        .run(searched)
        .await
        .unwrap_or_else(|refused: OpenSearchError| (vec![refused.body(); count], Vec::new()));
    done(responses)
}

/// The answer of the search `item` in a cluster.
async fn one_of(
    (cluster, engine, node): (&Arc<Cluster>, &Arc<Engine>, &Arc<Node>),
    reader: &Reader,
    item: Item,
    held: &mut Vec<Held>,
) -> Value {
    let started = (Instant::now(), item.phases);
    let answer = if ccs::names_remote(cluster, &item.index) {
        let ask = ccs::ask(&item.index, &item.raw, item.parsed.dfs);
        let search = ccs::search(cluster, engine, ask, item.parsed, reader.user());
        let search = cancel::within(item.limit, &item.index, Box::pin(search));
        admission::joined(node).run(search).await
    } else {
        let index = match options::available(engine, &item.options, &item.index) {
            Ok(Some(index)) => index,
            Ok(None) => return kept(options::nothing(), started, held),
            Err(refused) => return refused.body(),
        };
        let preference = Preference {
            routing: item.routing,
            ..Preference::default()
        };
        let at = (cluster, engine, reader);
        let search = crate::cluster::search::answer(at, &index, item.parsed, &item.raw, preference);
        let search = cancel::within(item.limit, &index, Box::pin(search));
        admission::joined(node).run(search).await
    };
    match answer {
        Ok(answer) => {
            let done = (item.piped.as_ref(), item.noted);
            match finished(answer, done, (engine, node, reader.subject())).await {
                Ok(answer) => kept(answer, started, held),
                Err(refused) => refused,
            }
        }
        Err(response) => crate::cluster::search::error_body(response).await,
    }
}

/// The `answer` of a search after its pipeline, whose models `by` asks, when it is noted for its user; the refusal when
/// that fails.
async fn finished(
    mut answer: Value,
    (piped, noted): (Option<&Piped>, Option<Noted>),
    (engine, node, subject): (&Arc<Engine>, &Arc<Node>, Option<&Subject>),
) -> Result<Value, Value> {
    if let Some(piped) = piped {
        let done = piped.finish(&mut answer, (node, subject)).await;
        done.map_err(OpenSearchError::body)?;
    }
    if let Some(noted) = noted {
        let kept = noted.keep(engine, node, &answer);
        kept.map_err(OpenSearchError::body)?;
    }
    Ok(answer)
}

/// The `answer` of a search that started at `started`, with its phases if they are asked for, which counts in `held` until all are sent; the refusal when there
/// is no memory for it. The search itself no longer counts.
fn kept(mut answer: Value, (started, has_phases): (Instant, bool), held: &mut Vec<Held>) -> Value {
    if has_phases {
        phases::show(&mut answer, started.elapsed());
    }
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
    run(state, reader, None, &uri, &query, &body).await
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
    run(state, reader, None, &uri, &query, &body).await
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
    run(state, reader, Some(&index), &uri, &query, &body).await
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
    run(state, reader, Some(&index), &uri, &query, &body).await
}
