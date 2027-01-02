//! Searches over the forecasters and over what they do, and whether there is one with a name.

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::IndexError;
use edgewit_detector::Refusal;

use super::{PURPOSE, Params};
use crate::{
    detectors::{
        checked,
        listed::{all, all_tasks, counted, matched},
    },
    error::OpenSearchError,
    params, render,
    state::AppState,
};

/// Checks that there is a body: unlike the detectors, the forecasters are not listed without one.
fn with_body(body: &Bytes) -> Result<(), OpenSearchError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body or source parameter is required").into());
    }
    Ok(())
}

/// Handles `GET /_plugins/_forecast/forecasters/_search`: searches the forecasters.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/_search",
    responses((status = 200, description = "Those that match."),
        (status = 400, description = "A search that Edgewit cannot run."))
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    with_body(&body)?;
    let answer = all(&state, PURPOSE, &body).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/_search",
    responses((status = 200, description = "Those that match."),
        (status = 400, description = "A search that Edgewit cannot run."))
)]
pub async fn search_post(
    state: State<AppState>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, uri, query, body).await
}

/// Handles `GET /_plugins/_forecast/forecasters/tasks/_search`: searches what the forecasters do now, and their last
/// trials.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/tasks/_search",
    responses((status = 200, description = "Those that match."),
        (status = 400, description = "A search that Edgewit cannot run."))
)]
pub async fn tasks(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    with_body(&body)?;
    let answer = all_tasks(&state, PURPOSE, &body).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/tasks/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/tasks/_search",
    responses((status = 200, description = "Those that match."),
        (status = 400, description = "A search that Edgewit cannot run."))
)]
pub async fn tasks_post(
    state: State<AppState>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    tasks(state, uri, query, body).await
}

/// Handles `GET /_plugins/_forecast/forecasters/count`: how many forecasters there are.
///
/// # Errors
///
/// The forecasters cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/count",
    responses((status = 200, description = "The `count`."))
)]
pub async fn count(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    Ok(render::json(&counted(&state, PURPOSE).await?, pretty))
}

/// Handles `GET /_plugins/_forecast/forecasters/match`: whether there is a forecaster with this `name`.
///
/// # Errors
///
/// 500 without a `name`, as in OpenSearch.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/match",
    params(
        ("name" = String, Query, description = "The name of a forecaster.")
    ),
    responses((status = 200, description = "Whether there is a `match`."))
)]
pub async fn matches(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["name"])?;
    let missing = || OpenSearchError::from(Refusal::status(500, "Fail to get config info"));
    let name = params::last(&query, "name").ok_or_else(missing)?;
    let answer = matched(&state, PURPOSE, name).await?;
    Ok(render::json(&answer, pretty))
}
