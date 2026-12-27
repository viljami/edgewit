//! `POST /{index}/_delete_by_query` (T-148): deletes the documents a query matches, as a task that
//! `wait_for_completion=false` runs in the background (ADR 0041).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use std::time::Instant;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    delete_by_query::{self, BATCH_SIZE, Request, Rewrite},
    error::IndexError,
    json_tree::{Kind, Node},
    progress::Progress,
    search,
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    indices::reject_path,
    params,
    preference::Preference,
    render,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
    tasks::{self, rethrottle},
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
    "expand_wildcards",
    "routing",
    "preference",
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
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    by_query(
        (state, Reader::new(caller.as_deref())),
        index,
        (&uri, &headers),
        &query,
        &body,
        Rewrite::Delete,
    )
    .await
}

/// Runs a delete or update by query on this node's primaries, as a task (ADR 0041), of the documents `reader` may see
/// (ADR 0243).
pub(crate) async fn by_query(
    (state, reader): (AppState, Reader),
    index: String,
    (uri, headers): (&Uri, &HeaderMap),
    query: &[(String, String)],
    body: &[u8],
    rewrite: Rewrite,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let refresh = params::boolean(query, "refresh")?.unwrap_or(false);
    let wait = tasks::api::waits(query)?;
    let only = Preference::parse(query)
        .map_err(OpenSearchError::from)?
        .only();
    let rate = rethrottle::check(query)?;
    let started = Instant::now();
    let request = parse(query, body, rewrite)?;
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
    let engine = state.engine;
    let work: tasks::api::Work = Box::new(move |progress| {
        progress.pace().set(rate);
        let (targets, filters) = restrictions::targets(&engine, &reader, &index)?;
        let targets = (&only.keep(&engine, &index, targets)[..], &filters);
        let done = delete_by_query::run(targets, &request, refresh, progress)?;
        Ok(respond(&done, rewrite, (progress, started)))
    });
    tasks::api::run(&state.tasks, (wait, headers), task, pretty, work).await
}

/// The status and body of a finished delete or update by query.
fn respond(
    done: &delete_by_query::Deleted,
    rewrite: Rewrite,
    timing: (&Progress, Instant),
) -> (StatusCode, Value) {
    let changed = match rewrite {
        Rewrite::Delete => vec![("deleted", done.deleted)],
        Rewrite::Update => vec![("updated", done.updated), ("deleted", 0)],
    };
    let failures = done.conflicts.iter().map(|(id, error)| {
        let index = &error.index;
        let cause = OpenSearchError::from(error.clone()).cause();
        json!({"index": index, "id": id, "cause": cause, "status": 409})
    });
    let counters = [("total", done.total)].into_iter().chain(changed).chain([
        ("batches", done.batches),
        ("version_conflicts", done.version_conflicts),
        ("noops", 0),
    ]);
    let (status, mut body) = answer(counters, &failures.collect::<Vec<_>>(), timing);
    if done.cancelled {
        body["canceled"] = CANCELED.into();
    }
    (status, body)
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
    let mut max_docs = params::int(query, "max_docs")?.map(i64::from);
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
        } else if field.name == "script" {
            return Err(OpenSearchError::illegal_argument(
                "[script] is not supported by Edgewit: there is no scripting language",
            ));
        } else {
            search_fields.push(field.clone());
        }
    }
    if rewrite == Rewrite::Delete && !search_fields.iter().any(|field| field.name == "query") {
        return Err(IndexError::validation("query is missing").into());
    }
    if max_docs.is_some_and(|max| max < 1) {
        return Err(OpenSearchError::illegal_argument(
            "[max_docs] should be >= [slices]",
        ));
    }
    let search_body = Node {
        kind: Kind::Object(search_fields),
        ..node
    };
    let parsed = search::request::search(Some(&search_body), None, None)?;
    Ok(Request {
        rewrite,
        query: search::hybrid::scrolled(parsed)?,
        max_docs: max_docs.and_then(|max| u64::try_from(max).ok()),
        batch: batch(query)?,
        proceed,
    })
}

/// `scroll_size`: how many documents a batch has at most.
fn batch(query: &[(String, String)]) -> Result<usize, OpenSearchError> {
    match params::int(query, "scroll_size")?.map(usize::try_from) {
        None => Ok(BATCH_SIZE),
        Some(Ok(0)) => {
            Err(IndexError::validation("[size] cannot be [0] in a scroll context").into())
        }
        Some(Ok(size)) => Ok(size),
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
