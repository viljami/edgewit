//! `POST /{index}/_delete_by_query` (T-148): deletes the documents a query matches.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use std::{sync::Arc, time::Instant};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    delete_by_query::{self, Deleted, Request},
    engine::Engine,
    error::IndexError,
    json_tree::{Kind, Node},
    search,
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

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
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = params::boolean(&query, "refresh")?.unwrap_or(false);
    let started = Instant::now();
    let request = parse(&query, &body)?;
    let deleted =
        blocking(move || delete_by_query::run(&engine, &index, &request, refresh)).await?;
    let (status, body) = answer(&deleted, started);
    Ok((status, render::json(&body, pretty)).into_response())
}

/// The request from the URL parameters and the body.
fn parse(query: &[(String, String)], body: &[u8]) -> Result<Request, OpenSearchError> {
    if params::boolean(query, "wait_for_completion")? == Some(false) {
        return Err(OpenSearchError::illegal_argument(
            "wait_for_completion=false is not supported by Edgewit: there are no tasks",
        ));
    }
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
        } else {
            search_fields.push(field.clone());
        }
    }
    if !search_fields.iter().any(|field| field.name == "query") {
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
        query: parsed.query,
        max_docs: max_docs.and_then(|max| u64::try_from(max).ok()),
        proceed,
    })
}

/// The response's status and body: 409 with the conflict as the failure when one stopped the request.
fn answer(deleted: &Deleted, started: Instant) -> (StatusCode, Value) {
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let failures: Vec<Value> = deleted
        .conflict
        .iter()
        .map(|(index, id)| {
            json!({
                "index": index,
                "id": id,
                "cause": {
                    "type": "version_conflict_engine_exception",
                    "reason": format!("[{id}]: version conflict, document already deleted"),
                    "index": index,
                },
                "status": 409,
            })
        })
        .collect();
    let status = if failures.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::CONFLICT
    };
    let body = json!({
        "took": took,
        "timed_out": false,
        "total": deleted.total,
        "deleted": deleted.deleted,
        "batches": deleted.batches,
        "version_conflicts": deleted.version_conflicts,
        "noops": 0,
        "retries": {"bulk": 0, "search": 0},
        "throttled_millis": 0,
        "requests_per_second": -1.0,
        "throttled_until_millis": 0,
        "failures": failures,
    });
    (status, body)
}
