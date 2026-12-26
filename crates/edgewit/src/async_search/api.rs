//! `_plugins/_asynchronous_search`: starts a search, answers how far it is, deletes it, and counts them.
//! <https://docs.opensearch.org/3.10/search-plugins/async/index/>

use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

use axum::{
    Extension,
    body::{Bytes, to_bytes},
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    search::now,
};
use serde_json::{Map, Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{Active, AsyncSearches, Outcome, Owner, State as Step, after, limits, missing, plain};
use crate::{
    documented,
    error::OpenSearchError,
    indices::blocking,
    node::Node,
    nodes, opaque_id, params, render,
    rollups::answer,
    search::{Request, prepared::Prepared, scroll::Holders},
    security::{Caller, audit, restrictions::Reader, user_name},
    state::AppState,
};

const WAIT: &str = "wait_for_completion_timeout";
const KEEP_ALIVE: &str = "keep_alive";
const KEEP: &str = "keep_on_completion";

/// The shortest `keep_alive` of a new search.
const LEAST: Duration = Duration::from_secs(60);

type Params = Query<Vec<(String, String)>>;
type Who = Option<Extension<Caller>>;

/// The routes of asynchronous searches.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(submit_all)))
        .routes(documented(&[Method::POST], routes!(submit)))
        .routes(documented(
            &[Method::GET, Method::DELETE],
            routes!(get, delete),
        ))
        .routes(documented(&[Method::GET], routes!(stats)))
        .routes(documented(&[Method::GET], routes!(stats_of)))
}

/// Handles `POST /{index}/_plugins/_asynchronous_search`: starts the search that the body describes, and answers with
/// its result, or with `RUNNING` when `wait_for_completion_timeout` is over first.
///
/// # Errors
///
/// 400 for a request OpenSearch refuses, 429 when too many searches run. An error of the search itself is in the answer.
#[utoipa::path(
    post,
    path = "/{index}/_plugins/_asynchronous_search",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`id`, `state`, `start_time_in_millis`, `expiration_time_in_millis`, and `response` or `error`."))
)]
pub async fn submit(
    State(state): State<AppState>,
    caller: Who,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let request = request(caller.as_deref(), Some(index), uri, query, body);
    start(state, request).await
}

/// Handles `POST /_plugins/_asynchronous_search`: a search of every index, or of the `pit` in the body.
///
/// # Errors
///
/// Those of `POST /{index}/_plugins/_asynchronous_search`.
#[utoipa::path(
    post,
    path = "/_plugins/_asynchronous_search",
    responses((status = 200, description = "`id`, `state`, `start_time_in_millis`, `expiration_time_in_millis`, and `response` or `error`."))
)]
pub async fn submit_all(
    State(state): State<AppState>,
    caller: Who,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let request = request(caller.as_deref(), None, uri, query, body);
    start(state, request).await
}

fn request(
    caller: Option<&Caller>,
    index: Option<String>,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
) -> Request {
    Request {
        method: Method::POST,
        indexless: index.is_none(),
        index: index.unwrap_or_else(|| "_all".to_owned()),
        uri,
        query,
        body,
        user: user_name(caller),
        reader: Reader::new(caller),
    }
}

/// The time in the parameter `name`, or `default`; `None` for `-1`.
fn time(
    query: &[(String, String)],
    name: &str,
    default: Duration,
) -> Result<Option<Duration>, OpenSearchError> {
    params::time_value(query, name)?;
    Ok(params::last(query, name).map_or(Some(default), params::duration))
}

/// What a request for a new search says besides the search.
struct Asked {
    keep_alive: Duration,
    wait: Duration,
    keeps: bool,
}

impl Asked {
    fn read(query: &[(String, String)], search: &Prepared) -> Result<Self, OpenSearchError> {
        let wait = time(query, WAIT, Duration::from_secs(1))?;
        let keep_alive = time(query, KEEP_ALIVE, Duration::from_secs(86_400))?;
        let keeps = params::boolean(query, KEEP)?.unwrap_or(false);
        let mut mistakes = Vec::new();
        if search.only_suggests() {
            mistakes.push("suggest-only queries are not supported".to_owned());
        }
        if params::last(query, "scroll").is_some() {
            mistakes.push("scrolls are not supported".to_owned());
        }
        if keep_alive.is_none_or(|time| time < LEAST) {
            let given = keep_alive.map_or_else(|| "-1".to_owned(), limits::text);
            mistakes.push(format!(
                "[{KEEP_ALIVE}] must be greater than 1 minute, got: {given}"
            ));
        }
        if wait.is_none() {
            mistakes.push(format!(
                "[{WAIT}] must be greater than 0 milliseconds, got: -1"
            ));
        }
        match (keep_alive, wait) {
            (Some(keep_alive), Some(wait)) if mistakes.is_empty() => Ok(Self {
                keep_alive,
                wait,
                keeps,
            }),
            _ => Err(IndexError::validations(&mistakes).into()),
        }
    }
}

/// Cancels a search whose client left before it had an answer, and with it the id.
struct Unanswered<'a> {
    searches: &'a AsyncSearches,
    id: Option<&'a str>,
}

impl Drop for Unanswered<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.searches.cancel(id);
        }
    }
}

async fn start(state: AppState, request: Request) -> Result<Response, Response> {
    let node = Arc::clone(&state.node);
    let query = request.query.clone();
    let owner = Owner::new(request.reader.user());
    let held = Holders {
        contexts: state.contexts,
        engine: state.engine,
        cluster: state.cluster,
    };
    let (search, shown) = Prepared::new(held, request, &[WAIT, KEEP_ALIVE, KEEP])?;
    let asked = Asked::read(&query, &search)?;
    limits::check(&node.settings, limits::KEEP_ALIVE, asked.keep_alive)?;
    limits::check(&node.settings, limits::WAIT, asked.wait)?;
    let typed = params::boolean(&query, "typed_keys")? == Some(true);
    let active = Active::new(asked.keep_alive, asked.keeps, search.shards(), owner);
    let active = Arc::new(active);
    let id = node
        .async_searches
        .insert(Arc::clone(&active), limits::concurrent(&node.settings))
        .map_err(OpenSearchError::from)?;
    let mut unanswered = Unanswered {
        searches: &node.async_searches,
        id: Some(&id),
    };
    let work = run(Arc::clone(&node), id.clone(), search, typed);
    let task = tokio::spawn(opaque_id::carried_on(audit::carried_on(work)));
    active.runs_as(task.abort_handle());
    let step = active.settled(asked.wait).await;
    unanswered.id = None;
    let body = show(&id, &active, step, shown.as_int, |answer| answer)?;
    let mut response = render::json(&body, shown.pretty);
    response
        .extensions_mut()
        .insert(audit::compliance::Recorded);
    Ok(response)
}

/// Runs `search`, the one with the id `id`, to its end.
async fn run(node: Arc<Node>, id: String, search: Prepared, typed: bool) {
    let limit = limits::running_time(&node.settings);
    let Ok(answer) = tokio::time::timeout(limit, search.run()).await else {
        node.async_searches.cancel(&id);
        return;
    };
    let outcome = match answer {
        Ok(answer) => {
            audit::compliance::documents_found(&answer);
            Outcome::Response(answer)
        }
        Err(refusal) => Outcome::Error(error_of(refusal).await),
    };
    // A thread of its own: the result may go to disk. It ends also when the search is deleted meanwhile.
    let kept = tokio::task::spawn_blocking(move || {
        let plain = match &outcome {
            Outcome::Response(answer) if typed => Outcome::Response(plain::names(answer.clone())),
            other => other.clone(),
        };
        let keeps_failures = node.settings.is_on(limits::KEEP_FAILURES);
        node.async_searches
            .finish(&id, outcome, &plain, keeps_failures);
    });
    if let Err(failed) = kept.await
        && failed.is_panic()
    {
        std::panic::resume_unwind(failed.into_panic());
    }
}

/// The error in `refusal`, as an asynchronous search shows it: without `root_cause`.
async fn error_of(refusal: Response) -> Value {
    let bytes = to_bytes(refusal.into_body(), usize::MAX).await;
    let body: Value = bytes
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut error = body.get("error").cloned().unwrap_or_default();
    if let Some(error) = error.as_object_mut() {
        error.remove("root_cause");
    }
    error
}

/// How a search is shown whose `step` a request found; `read` changes the result for that request.
///
/// # Errors
///
/// A 404 when it was cancelled.
fn show(
    id: &str,
    search: &Active,
    step: Step,
    as_int: bool,
    read: impl FnOnce(Value) -> Value,
) -> Result<Value, OpenSearchError> {
    let (state, outcome) = match step {
        Step::Running => ("RUNNING", Outcome::Response(search.partial())),
        Step::Done(outcome, keeps) => {
            let state = if keeps { "PERSISTING" } else { "CLOSED" };
            let outcome = match Arc::unwrap_or_clone(outcome) {
                Outcome::Response(answer) => {
                    let mut answer = read(answer);
                    if as_int {
                        crate::search::options::plain_total(&mut answer);
                    }
                    Outcome::Response(answer)
                }
                error @ Outcome::Error(_) => error,
            };
            (state, outcome)
        }
        Step::Cancelled => return Err(missing(id).into()),
    };
    let times = (search.started, search.expires.load(Relaxed));
    Ok(rendered(id, state, times, outcome))
}

fn rendered(id: &str, state: &str, (started, expires): (i64, i64), outcome: Outcome) -> Value {
    let mut body = json!({
        "id": id,
        "state": state,
        "start_time_in_millis": started,
        "expiration_time_in_millis": expires,
    });
    let (name, value) = match outcome {
        Outcome::Response(answer) => ("response", answer),
        Outcome::Error(error) => ("error", error),
    };
    body[name] = value;
    body
}

/// Handles `GET /_plugins/_asynchronous_search/{id}`: how far the search is, and its result once it is done.
/// `wait_for_completion_timeout` waits for that, and `keep_alive` sets anew when the search expires.
///
/// # Errors
///
/// 404 for a search that is not there, that expired, or that is someone else's; 400 for a `keep_alive` that is too long.
#[utoipa::path(
    get,
    path = "/_plugins/_asynchronous_search/{id}",
    params(("id" = String, Path, description = "The `id` of the search.")),
    responses((status = 200, description = "`id`, `state`, `start_time_in_millis`, `expiration_time_in_millis`, and `response` or `error`."))
)]
pub async fn get(
    State(node): State<Arc<Node>>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[WAIT, KEEP_ALIVE])?;
    let pretty = render::is_pretty(&query)?;
    let wait = time(&query, WAIT, Duration::ZERO)?.unwrap_or_default();
    let keep_alive = time(&query, KEEP_ALIVE, Duration::ZERO)?.unwrap_or_default();
    limits::check(&node.settings, limits::KEEP_ALIVE, keep_alive)?;
    let expires = params::last(&query, KEEP_ALIVE).map(|_| after(now(), keep_alive));
    let searches = &node.async_searches;
    let reader = Reader::new(caller.as_deref());
    if !searches.admits(&id, reader.user(), now()) {
        return Err(OpenSearchError::from(missing(&id)).into());
    }
    if let Some(active) = searches.active(&id) {
        if let Some(expires) = expires {
            active.expires.store(expires, Relaxed);
        }
        let step = active.settled(wait).await;
        let body = show(&id, &active, step, false, plain::names)?;
        return Ok(render::json(&body, pretty));
    }
    let node = Arc::clone(&node);
    let body = blocking(move || {
        let kept = &node.async_searches.kept;
        if let Some(expires) = expires {
            kept.extend(&id, expires).map_err(|err| unreadable(&err))?;
        }
        let (about, outcome) = kept
            .read(&id)
            .map_err(|err| unreadable(&err))?
            .ok_or_else(|| missing(&id))?;
        let times = (about.started, about.expires);
        Ok(rendered(&id, "STORE_RESIDENT", times, outcome))
    })
    .await?;
    Ok(render::json(&body, pretty))
}

fn unreadable(err: &std::io::Error) -> IndexError {
    IndexError::of(
        ErrorKind::IoException,
        format!("cannot read the result of the asynchronous search: {err}"),
    )
}

/// Handles `DELETE /_plugins/_asynchronous_search/{id}`: stops the search if it runs, and deletes its result.
///
/// # Errors
///
/// 404 for a search that is not there or that is someone else's.
#[utoipa::path(
    delete,
    path = "/_plugins/_asynchronous_search/{id}",
    params(("id" = String, Path, description = "The `id` of the search.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn delete(
    State(node): State<Arc<Node>>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(&uri, &query, &[], move || {
        let searches = &node.async_searches;
        let was_there = searches.admits(&id, reader.user(), now())
            && (searches.cancel(&id) | searches.kept.remove(&id));
        if was_there {
            Ok(json!({"acknowledged": true}))
        } else {
            Err(missing(&id))
        }
    })
    .await
}

/// Handles `GET /_plugins/_asynchronous_search/stats`: how many searches each node started, ended, kept and refused.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_asynchronous_search/stats",
    responses((status = 200, description = "`asynchronous_search_stats` of each node."))
)]
pub async fn stats(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    counted(node, None, &uri, &query).await
}

/// Handles `GET /_plugins/_asynchronous_search/_nodes/{node_id}/stats`.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_asynchronous_search/_nodes/{node_id}/stats",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "`asynchronous_search_stats` of the matching nodes."))
)]
pub async fn stats_of(
    State(node): State<Arc<Node>>,
    Path(node_id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    counted(node, Some(node_id), &uri, &query).await
}

async fn counted(
    node: Arc<Node>,
    selected: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    answer(uri, query, &[], move || {
        let mut found = Map::new();
        if selected.is_none_or(|list| nodes::selects(&node, &list)) {
            let stats = json!({"asynchronous_search_stats": node.async_searches.stats()});
            found.insert(node.id.clone(), stats);
        }
        let count = found.len();
        Ok(json!({
            "_nodes": {"total": count, "successful": count, "failed": 0},
            "cluster_name": node.cluster_name,
            "nodes": found,
        }))
    })
    .await
}
