//! `_start`, `_stop` and `_run_once`: a forecaster says what it expects as documents come in, or tries itself once on those
//! that are there.

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use serde_json::json;

use super::{PURPOSE, Params};
use crate::{
    detectors::{
        checked,
        jobs::{begin, end, try_once},
        store,
        written::generate,
    },
    render,
    state::AppState,
};

const PARAMS: &[&str] = &["if_seq_no", "if_primary_term"];

/// Handles `POST /_plugins/_forecast/forecasters/{id}/_start`: the forecaster looks at each interval from now on.
///
/// # Errors
///
/// 200 with an error when it does so already, as in OpenSearch, 400 when it has no feature, 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/_start",
    params(
        ("id" = String, Path, description = "The forecaster.")
    ),
    responses((status = 200, description = "The `_id` of the forecaster."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, PARAMS)?;
    let task = generate()?;
    let answer = store::edit(&state, PURPOSE, move |stored| {
        begin(stored, &id, task, None)
    });
    Ok(render::json(&json!({"_id": answer.await?}), pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/{id}/_stop`: the forecaster looks at no more intervals. What it learnt is kept.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/_stop",
    params(
        ("id" = String, Path, description = "The forecaster.")
    ),
    responses((status = 200, description = "The `_id` of the forecaster."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, PARAMS)?;
    let answer = store::edit(&state, PURPOSE, move |stored| end(stored, &id, false));
    Ok(render::json(&json!({"_id": answer.await?}), pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/{id}/_run_once`: the forecaster learns from the documents that are there, and
/// writes what it expected after each row and what it expects now. Its task says when that is done.
///
/// # Errors
///
/// 409 while it runs, 500 without the id, as in OpenSearch.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/_run_once",
    params(
        ("id" = String, Path, description = "The forecaster.")
    ),
    responses((status = 200, description = "The `task_id` of the trial."),
        (status = 409, description = "The forecaster runs."),
        (status = 500, description = "No such forecaster."))
)]
pub async fn run_once(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, PARAMS)?;
    let task = generate()?;
    let answer = store::edit(&state, PURPOSE, move |stored| try_once(stored, &id, task));
    Ok(render::json(&json!({"task_id": answer.await?}), pretty))
}
