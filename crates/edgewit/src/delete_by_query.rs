//! `POST /{index}/_delete_by_query` (T-148): deletes the documents a query matches, as a task that
//! `wait_for_completion=false` runs in the background (ADR 0041).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use std::time::Instant;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    delete_by_query::{self, Request, Rewrite},
    error::IndexError,
    json_tree::{Kind, Node},
    search,
};
use serde_json::{Value, json};

use crate::{error::OpenSearchError, indices::reject_path, params, render, state::AppState, tasks};

/// The parameters besides the global ones. `slices`, `scroll_size`, `scroll`, `requests_per_second`,
/// `wait_for_active_shards` and `timeout` are accepted and change nothing: one shard deletes in one pass.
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
];

/// Handles `POST /{index}/_delete_by_query`.
///
/// # Errors
///
/// 400 for a bad parameter or body (the search errors included), 404 for a missing index, 409 when a document was
/// already gone and `conflicts` is not `proceed`, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_delete_by_query",
    params(("index" = String, Path, description = "An index expression: names, aliases, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`total`, `deleted`, `batches` and the other counters."))
)]
pub async fn post(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    by_query(state, index, &uri, &query, &body, Rewrite::Delete).await
}

/// Runs a delete or update by query on this node's primaries, as a task (ADR 0041).
pub(crate) async fn by_query(
    state: AppState,
    index: String,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
    rewrite: Rewrite,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let refresh = params::boolean(query, "refresh")?.unwrap_or(false);
    let wait = tasks::api::waits(query)?;
    if !wait && state.cluster.is_some() {
        return Err(OpenSearchError::illegal_argument(IN_A_CLUSTER).into());
    }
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
        let done = delete_by_query::run(&engine, &index, &request, refresh, progress)?;
        Ok(respond(&done, rewrite, started))
    });
    tasks::api::run(&state.tasks, wait, task, pretty, work).await
}

/// `wait_for_completion=false` in a cluster, where each node runs its part.
pub(crate) const IN_A_CLUSTER: &str = "wait_for_completion=false is not supported by Edgewit in a cluster yet: each node runs its part of the request";

/// The status and body of a finished delete or update by query.
fn respond(
    done: &delete_by_query::Deleted,
    rewrite: Rewrite,
    started: Instant,
) -> (StatusCode, Value) {
    let changed = match rewrite {
        Rewrite::Delete => vec![("deleted", done.deleted)],
        Rewrite::Update => vec![("updated", done.updated), ("deleted", 0)],
    };
    let failures = done.conflict.iter().map(|(index, id)| {
        let reason = match rewrite {
            Rewrite::Delete => format!("[{id}]: version conflict, document already deleted"),
            Rewrite::Update => format!("[{id}]: version conflict, document missing"),
        };
        failure(index, id, "version_conflict_engine_exception", &reason, 409)
    });
    let counters = [("total", done.total)].into_iter().chain(changed).chain([
        ("batches", done.batches),
        ("version_conflicts", done.version_conflicts),
        ("noops", 0),
    ]);
    let (status, mut body) = answer(counters, &failures.collect::<Vec<_>>(), started);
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
    let mut max_docs = params::last(query, "max_docs")
        .map(|value| {
            value.parse::<i64>().map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "Failed to parse int parameter [max_docs] with value [{value}]"
                ))
            })
        })
        .transpose()?;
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
        query: parsed.query,
        max_docs: max_docs.and_then(|max| u64::try_from(max).ok()),
        proceed,
    })
}

/// One entry of a by query response's `failures`.
pub(crate) fn failure(index: &str, id: &str, kind: &str, reason: &str, status: u16) -> Value {
    json!({
        "index": index,
        "id": id,
        "cause": {"type": kind, "reason": reason, "index": index},
        "status": status,
    })
}

/// The response's status and body: the `counters`, and the status of the first failure when one stopped the
/// request.
pub(crate) fn answer<'a>(
    counters: impl IntoIterator<Item = (&'a str, u64)>,
    failures: &[Value],
    started: Instant,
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
        "throttled_millis": 0,
        "requests_per_second": -1.0,
        "throttled_until_millis": 0,
        "failures": failures,
    });
    for (name, count) in counters {
        body[name] = count.into();
    }
    (status, body)
}
