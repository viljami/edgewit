//! `requests_per_second` of `_reindex`, `_update_by_query` and `_delete_by_query`, and `_rethrottle`, which changes it
//! while the job runs (ADR 0396).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::Response,
};
use edgewit_core::{
    error::IndexError,
    java_number,
    progress::{Progress, Rate},
};
use serde_json::Value;

use super::{
    PARENT,
    api::{by_node, failed_node, group_by, grouped, parse},
};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// The parameter.
pub const NAME: &str = "requests_per_second";

const PARAMS: &[&str] = &[NAME, "group_by"];

/// The rate that `query` asks for; `-1` for no limit.
///
/// # Errors
///
/// A 400 for a value that is no number above 0.
pub fn rate(query: &[(String, String)]) -> Result<Option<Rate>, OpenSearchError> {
    let Some(value) = params::last(query, NAME) else {
        return Ok(None);
    };
    let refused = || {
        IndexError::illegal_argument(
            "[requests_per_second] must be a float greater than 0. Use -1 to disable throttling.",
        )
    };
    let given = java_number::parse_float(value)
        .ok_or_else(|| refused().with_caused_by(java_number::refusal(value)))?;
    let none = given.to_bits() == (-1.0_f32).to_bits();
    let rate = if none {
        Some(Rate::UNLIMITED)
    } else {
        Rate::new(given)
    };
    Ok(Some(rate.ok_or_else(refused)?))
}

/// Gives `progress` the rate that a job of `query` starts with.
///
/// # Errors
///
/// Those of [`rate`].
pub fn check(query: &[(String, String)]) -> Result<Rate, OpenSearchError> {
    Ok(rate(query)?.unwrap_or(Rate::UNLIMITED))
}

/// Puts the rate and the waits of `progress` into `shown`, a job's status or answer.
pub fn show(progress: &Progress, shown: &mut Value) {
    let throttle = progress.pace().throttle();
    let millis = |time: std::time::Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    shown["throttled_millis"] = millis(throttle.waited).into();
    shown[NAME] = number(throttle.rate);
    shown["throttled_until_millis"] = millis(throttle.left).into();
}

/// `rate` in its shortest form, as Java shows a `float`.
#[must_use]
pub fn number(rate: Rate) -> Value {
    let shortest = rate.shown().to_string();
    shortest.parse().unwrap_or(-1.0_f64).into()
}

/// Handles `POST /_reindex/{task_id}/_rethrottle`.
///
/// # Errors
///
/// A 400 for a malformed id, an unknown parameter, or a missing or bad `requests_per_second`.
#[utoipa::path(
    post,
    path = "/_reindex/{task_id}/_rethrottle",
    params(("task_id" = String, Path, description = "`<node id>:<number>`, as the request that started it answered.")),
    responses((status = 200, description = "The task with its new rate, by node; `node_failures` when it is not running."))
)]
pub async fn reindex(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    rethrottle(&state, &task_id, (&uri, &headers), &query)
}

/// Handles `POST /_update_by_query/{task_id}/_rethrottle`.
///
/// # Errors
///
/// Those of [`reindex`].
#[utoipa::path(
    post,
    path = "/_update_by_query/{task_id}/_rethrottle",
    params(("task_id" = String, Path, description = "`<node id>:<number>`, as the request that started it answered.")),
    responses((status = 200, description = "The task with its new rate, by node; `node_failures` when it is not running."))
)]
pub async fn update_by_query(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    rethrottle(&state, &task_id, (&uri, &headers), &query)
}

/// Handles `POST /_delete_by_query/{task_id}/_rethrottle`.
///
/// # Errors
///
/// Those of [`reindex`].
#[utoipa::path(
    post,
    path = "/_delete_by_query/{task_id}/_rethrottle",
    params(("task_id" = String, Path, description = "`<node id>:<number>`, as the request that started it answered.")),
    responses((status = 200, description = "The task with its new rate, by node; `node_failures` when it is not running."))
)]
pub async fn delete_by_query(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    rethrottle(&state, &task_id, (&uri, &headers), &query)
}

/// Sets the rate of task `task_id`, or of its parts on this node when another node of the cluster asks with [`PARENT`].
fn rethrottle(
    state: &AppState,
    task_id: &str,
    (uri, headers): (&Uri, &HeaderMap),
    query: &[(String, String)],
) -> Result<Response, Response> {
    let (node, number) = parse(task_id)?;
    let rate = rate(query)?.ok_or_else(|| {
        OpenSearchError::illegal_argument("requests_per_second is a required parameter")
    })?;
    params::check(uri, query, PARAMS)?;
    let group = group_by(query)?;
    let pretty = render::is_pretty(query)?;
    let of_parts = headers.contains_key(PARENT);
    let here = node == state.tasks.node();
    let found = state.tasks.rethrottle(rate, |id, parent| {
        if of_parts {
            parent == Some(task_id)
        } else {
            here && number == Some(id)
        }
    });
    let failed = found.is_empty();
    let mut body = grouped(by_node(&state.node, &state.tasks, found), group);
    if failed {
        let missing = format!("task [{task_id}] is missing");
        body["node_failures"] = failed_node(&state.tasks, node, &missing);
    }
    Ok(render::json(&body, pretty))
}

#[cfg(test)]
mod tests;
