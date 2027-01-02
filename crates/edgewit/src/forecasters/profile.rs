//! How a forecaster is.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};

use super::{PURPOSE, Params, Who};
use crate::{
    detectors::{
        checked,
        profile::{PARAMS, of},
    },
    params, render,
    state::AppState,
};

/// Handles `GET /_plugins/_forecast/forecasters/{id}/_profile`: the state of a forecaster and why it failed, with
/// `_all=true` also its models, how much it still has to learn and its last trial. With an `entity` in the body, that of
/// the entity.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/{id}/_profile",
    params(
        ("id" = String, Path, description = "The forecaster."),
        ("_all" = Option<bool>, Query, description = "Whether to show everything.")
    ),
    responses((status = 200, description = "How it is."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn profile(
    State(state): State<AppState>,
    caller: Who,
    path: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    let parts = Path((path.0, "state,error".into()));
    profile_part(State(state), caller, parts, uri, query, body).await
}

/// Handles `POST /_plugins/_forecast/forecasters/{id}/_profile`: that of `GET`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/_profile",
    params(
        ("id" = String, Path, description = "The forecaster."),
        ("_all" = Option<bool>, Query, description = "Whether to show everything.")
    ),
    responses((status = 200, description = "How it is."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn profile_post(
    state: State<AppState>,
    caller: Who,
    path: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    profile(state, caller, path, uri, query, body).await
}

/// Handles `GET /_plugins/_forecast/forecasters/{id}/_profile/{types}`: only these parts of the profile, such as
/// `models,init_progress`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/{id}/_profile/{types}",
    params(
        ("id" = String, Path, description = "The forecaster."),
        ("types" = String, Path, description = "The parts, separated by commas.")
    ),
    responses((status = 200, description = "How it is."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn profile_part(
    State(state): State<AppState>,
    caller: Who,
    Path((id, types)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, PARAMS)?;
    let all = params::boolean(&query, "_all")? == Some(true);
    let types = if all { "_all" } else { types.as_str() };
    let shown = of(&state, PURPOSE, caller, (&id, types, &body)).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/{id}/_profile/{types}`: that of `GET`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/_profile/{types}",
    params(
        ("id" = String, Path, description = "The forecaster."),
        ("types" = String, Path, description = "The parts, separated by commas.")
    ),
    responses((status = 200, description = "How it is."),
        (status = 404, description = "No such forecaster."))
)]
pub async fn profile_part_post(
    state: State<AppState>,
    caller: Who,
    path: Path<(String, String)>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    profile_part(state, caller, path, uri, query, body).await
}
