//! `POST /{index}/_delete_by_query` (T-148): deletes the documents a query matches, as a task that
//! `wait_for_completion=false` runs in the background (ADR 0041).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use std::time::Instant;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    delete_by_query::{self, BATCH_SIZE, Deleted, Request, Rewrite},
    engine::Engine,
    error::IndexError,
    json_tree::{Kind, Node},
    matches::pick::Pick,
    painless,
    progress::Progress,
    search::{self, request::SearchRequest},
};
use serde_json::{Value, json};

use crate::{
    cluster::take::{self, Take},
    error::OpenSearchError,
    index_options::{self, Closed, available_or_none},
    indices::reject_path,
    ingest::{Ingest, again::ByQuery},
    params,
    preference::Preference,
    render,
    search::{
        pit::on_index_path,
        scrolled::{self, Scrolled},
        search_type, url_query,
    },
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
    tasks::{self, rethrottle},
    workload::busy,
};

/// The parameters besides the global ones. `slices`, `scroll`, `wait_for_active_shards` and `timeout` are accepted and change nothing: one shard deletes in one pass.
const PARAMS: &[&str] = &[
    "refresh",
    "conflicts",
    "max_docs",
    "slices",
    "scroll_size",
    "scroll",
    "requests_per_second",
    "wait_for_active_shards",
    "wait_for_completion",
    "timeout",
    "routing",
    "preference",
    "size",
];

/// The pipeline that the documents of an update go through instead of the index's own.
const PIPELINE: &str = "pipeline";

/// The parameters of a search that OpenSearch takes here too, where they change nothing: what they shape is not in the
/// answer. `request_cache` is refused when it is on.
const OF_A_SEARCH: &[&str] = &[
    "_source",
    "_source_excludes",
    "_source_includes",
    "request_cache",
    "search_type",
    "stats",
    "version",
];

/// Handles `POST /{index}/_delete_by_query`.
///
/// # Errors
///
/// 400 for a bad parameter or body (the search errors included), 404 for a missing index, 409 when a document changed
/// or was gone when its delete came and `conflicts` is not `proceed`, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_delete_by_query",
    params(("index" = String, Path, description = "An index expression: names, aliases, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`total`, `deleted`, `batches` and the other counters."))
)]
pub async fn post(
    State(state): State<AppState>,
    ingest: Ingest,
    Path(index): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = reader(&ingest);
    by_query(
        (state, reader, ingest),
        index,
        (&uri, &headers),
        &query,
        body,
        Rewrite::Delete,
    )
    .await
}

/// What the user of a request with `ingest` may read.
pub(crate) fn reader(ingest: &Ingest) -> Reader {
    Reader::new(ingest.caller.clone().map(Caller).as_ref())
}

/// Refuses the parameters that a request by query does not take, and the values that are none.
fn check(uri: &Uri, query: &[(String, String)], rewrite: Rewrite) -> Result<(), OpenSearchError> {
    let known = [
        if rewrite == Rewrite::Update {
            &[PIPELINE]
        } else {
            &[][..]
        },
        PARAMS,
        OF_A_SEARCH,
        scrolled::PARAMS,
        index_options::OPTIONS,
        url_query::PARAMS,
    ]
    .concat();
    params::check(uri, query, &url_query::known(query, &known, false))?;
    params::boolean(query, "version")?;
    search_type(params::last(query, "search_type"))?;
    Ok(())
}

/// Runs a delete or update by query on this node's primaries, as a task (ADR 0041), of the documents `reader` may see
/// (ADR 0243).
pub(crate) async fn by_query(
    (state, reader, ingest): (AppState, Reader, Ingest),
    index: String,
    (uri, headers): (&Uri, &HeaderMap),
    query: &[(String, String)],
    body: Bytes,
    rewrite: Rewrite,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    check(uri, query, rewrite)?;
    let pipeline = params::last(query, PIPELINE).map(str::to_owned);
    let pretty = render::is_pretty(query)?;
    let refresh = params::boolean(query, "refresh")?.unwrap_or(false);
    let wait = tasks::api::waits(query)?;
    let only = Preference::parse(query)
        .map_err(OpenSearchError::from)?
        .only();
    let rate = rethrottle::check(query)?;
    let started = Instant::now();
    let body = scrolled::from_url(query, url_query::apply(query, body)?)?;
    let mut request = parse(query, &body, rewrite)?;
    let index = available_or_none(state.engine.catalog(), query, &index, Closed::LeftOut)?;
    let task = match rewrite {
        Rewrite::Delete => (
            "indices:data/write/delete/byquery",
            format!("delete-by-query [{index}]"),
        ),
        Rewrite::Update => (
            "indices:data/write/update/byquery",
            format!("update-by-query [{index}]"),
        ),
    };
    let take = Take::of(state.cluster.is_some(), headers);
    let engine = state.engine;
    let targets = move |engine: &Engine, search: &SearchRequest| {
        scrolled::check_on_shards(search, &index)?;
        let (targets, filters) = restrictions::targets(engine, &reader, &index)?;
        let names = targets.iter().map(|(meta, _)| &meta.name);
        engine.catalog().check_mutable(names)?;
        busy::refuse_search()?;
        Ok::<_, IndexError>((only.searched(engine, &index, targets)?, filters))
    };
    if take == Take::Ask {
        return take::answer(request.max_docs, move |limit| {
            let (targets, filters) = targets(&engine, &request.search)?;
            let pick = Pick {
                targets: &targets,
                request: &request.search,
                filters: &filters,
            };
            pick.first(limit)
        })
        .await;
    }
    request.max_docs = take.limit(request.max_docs);
    if let Some(script) = &mut request.script {
        script
            .find(engine.scripts())
            .map_err(OpenSearchError::from)?;
    }
    let work: tasks::api::Work = Box::new(move |progress| {
        progress.pace().set(rate);
        let (targets, filters) = targets(&engine, &request.search)?;
        if take == Take::Late {
            let late = Deleted {
                timed_out: true,
                ..Deleted::default()
            };
            return Ok(respond(&late, rewrite, (progress, started)));
        }
        let targets = (&targets[..], &filters);
        let pipelines = ByQuery {
            ingest: &ingest,
            engine: &engine,
            requested: pipeline.as_deref(),
        };
        let done = delete_by_query::run(targets, &request, &pipelines, refresh, progress)?;
        Ok(respond(&done, rewrite, (progress, started)))
    });
    tasks::api::run(&state.tasks, (wait, headers), task, pretty, work).await
}

/// The status and body of a finished delete or update by query.
fn respond(done: &Deleted, rewrite: Rewrite, timing: (&Progress, Instant)) -> (StatusCode, Value) {
    let changed = match rewrite {
        Rewrite::Delete => vec![("deleted", done.deleted)],
        Rewrite::Update => vec![("updated", done.updated), ("deleted", done.deleted)],
    };
    let failures = done.failures.iter().map(|failure| {
        let error = OpenSearchError::from(failure.error.clone());
        let status = error.status().as_u16();
        json!({"index": failure.index, "id": failure.id, "cause": error.cause(), "status": status})
    });
    let counters = [("total", done.total)].into_iter().chain(changed).chain([
        ("batches", done.batches),
        ("version_conflicts", done.version_conflicts),
        ("noops", done.noops),
    ]);
    let (status, mut body) = answer(counters, &failures.collect::<Vec<_>>(), timing);
    if done.cancelled {
        body["canceled"] = CANCELED.into();
    }
    if done.timed_out {
        return late(body);
    }
    (status, body)
}

/// The status and `body` of a request whose search took longer than its `timeout`.
pub(crate) fn late(mut body: Value) -> (StatusCode, Value) {
    body["timed_out"] = true.into();
    (StatusCode::REQUEST_TIMEOUT, body)
}

/// What a by query or reindex answer says when a cancel stopped it, as OpenSearch says it.
pub(crate) const CANCELED: &str = "by user request";

/// The request from the URL parameters and the body: a query, required unless `rewrite` updates (then everything).
fn parse(
    query: &[(String, String)],
    body: &[u8],
    rewrite: Rewrite,
) -> Result<Request, OpenSearchError> {
    let proceed = match params::last(query, "conflicts") {
        None | Some("abort") => false,
        Some("proceed") => true,
        Some(other) => {
            return Err(OpenSearchError::illegal_argument(format!(
                "conflicts may only be \"proceed\" or \"abort\" but was [{other}]"
            )));
        }
    };
    let mut max_docs = max_docs(query)?;
    let mut script = None;
    // An update by query without a body updates every document.
    let body = if rewrite == Rewrite::Update && body.iter().all(u8::is_ascii_whitespace) {
        b"{}".as_slice()
    } else {
        body
    };
    let Some(node) = search::request::body(body).map_err(OpenSearchError::from)? else {
        return Err(IndexError::validation("query is missing").into());
    };
    let mut search_fields = Vec::new();
    for field in node.fields().unwrap_or_default() {
        if field.name == "max_docs" {
            let Kind::Number(number) = &field.value.kind else {
                return Err(OpenSearchError::illegal_argument(
                    "[max_docs] must be a number",
                ));
            };
            max_docs = number.as_i64().or(max_docs);
        } else if field.name == "pit" {
            return Err(on_index_path());
        } else if field.name == "script" && rewrite == Rewrite::Update {
            script = painless::read_loosely(&field.value)?;
        } else {
            search_fields.push(field.clone());
        }
    }
    let has_query = search_fields.iter().any(|field| field.name == "query");
    check_max_docs(query, max_docs)?;
    let search_body = Node {
        kind: Kind::Object(search_fields),
        ..node
    };
    let is_cached = params::boolean(query, "request_cache")? == Some(true);
    let mut scrolled = Scrolled::parse(&search_body, is_cached)?;
    scrolled.check_slices(query);
    if rewrite == Rewrite::Delete && !has_query {
        scrolled.mistakes.push("query is missing".to_owned());
    }
    let size = scroll_size(query, scrolled.size)?;
    if size == Some(0) && scrolled.size != Some(0) {
        let first = "[size] cannot be [0] in a scroll context".to_owned();
        scrolled.mistakes.insert(0, first);
    }
    if !scrolled.mistakes.is_empty() {
        return Err(IndexError::validations(&scrolled.mistakes).into());
    }
    Ok(Request {
        rewrite,
        script,
        search: scrolled.search,
        max_docs: max_docs.and_then(|max| u64::try_from(max).ok()),
        batch: size.unwrap_or(BATCH_SIZE),
        proceed,
    })
}

/// `max_docs`, which `size` is the old name of.
fn max_docs(query: &[(String, String)]) -> Result<Option<i64>, OpenSearchError> {
    let (now, before) = (params::int(query, "max_docs")?, params::int(query, "size")?);
    match (now, before) {
        (Some(now), Some(before)) if now != before => Err(OpenSearchError::illegal_argument(
            format!("[max_docs] set to two different values [{before}] and [{now}]"),
        )),
        _ => Ok(now.or(before).map(i64::from)),
    }
}

/// Refuses a `max_docs` that leaves nothing for one of the request's `slices`.
pub(crate) fn check_max_docs(
    query: &[(String, String)],
    max_docs: Option<i64>,
) -> Result<(), OpenSearchError> {
    let least = scrolled::slices(query).unwrap_or(1);
    if max_docs.is_some_and(|max| max < least) {
        let why = "[max_docs] should be >= [slices]";
        return Err(OpenSearchError::illegal_argument(why));
    }
    Ok(())
}

/// How many documents a batch has at most: `scroll_size`, else the `size` of the body.
fn scroll_size(
    query: &[(String, String)],
    size: Option<usize>,
) -> Result<Option<usize>, OpenSearchError> {
    match params::int(query, "scroll_size")?.map(usize::try_from) {
        None => Ok(size),
        Some(Ok(size)) => Ok(Some(size)),
        Some(Err(_)) => {
            let given = params::last(query, "scroll_size").unwrap_or_default();
            Err(OpenSearchError::illegal_argument(format!(
                "[size] parameter cannot be negative, found [{given}]"
            )))
        }
    }
}

/// One entry of a reindex response's `failures`.
pub(crate) fn failure(index: &str, id: &str, kind: &str, reason: &str, status: u16) -> Value {
    let mut cause = json!({"type": kind, "reason": reason});
    // A plain Java exception to OpenSearch, which names no index.
    if kind != "illegal_argument_exception" {
        cause["index"] = index.into();
    }
    json!({
        "index": index,
        "id": id,
        "cause": cause,
        "status": status,
    })
}

/// The response's status and body: the `counters`, and the status of the first failure when one stopped the
/// request.
pub(crate) fn answer<'a>(
    counters: impl IntoIterator<Item = (&'a str, u64)>,
    failures: &[Value],
    (progress, started): (&Progress, Instant),
) -> (StatusCode, Value) {
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let status = failures
        .first()
        .and_then(|failure| failure["status"].as_u64())
        .and_then(|status| u16::try_from(status).ok())
        .and_then(|status| StatusCode::from_u16(status).ok())
        .unwrap_or(StatusCode::OK);
    let mut body = json!({
        "took": took,
        "timed_out": false,
        "retries": {"bulk": 0, "search": 0},
        "failures": failures,
    });
    rethrottle::show(progress, &mut body);
    for (name, count) in counters {
        body[name] = count.into();
    }
    (status, body)
}
