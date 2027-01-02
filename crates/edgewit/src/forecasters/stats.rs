//! How many forecasters there are and what they did.

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};

use super::{PURPOSE, Params};
use crate::{
    detectors::{checked, stats::shown},
    render,
    state::AppState,
};

/// Handles `GET /_plugins/_forecast/stats`: how many forecasters there are and what they did.
///
/// # Errors
///
/// The forecasters cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/stats",
    responses((status = 200, description = "The numbers of the cluster, and those of the node that runs the forecasters."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, PURPOSE, (&uri, None, "_all")).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_forecast/stats/{stats}`: only these numbers.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/stats/{stats}",
    params(
        ("stats" = String, Path, description = "The names of the numbers, separated by commas.")
    ),
    responses((status = 200, description = "The numbers."),
        (status = 400, description = "There is no such number."))
)]
pub async fn stats_part(
    State(state): State<AppState>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, PURPOSE, (&uri, None, &names)).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_forecast/{nodeId}/stats`: of the nodes, only the numbers of this one.
///
/// # Errors
///
/// The forecasters cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/{nodeId}/stats",
    params(
        ("nodeId" = String, Path, description = "The id of a node, or several with commas.")
    ),
    responses((status = 200, description = "The numbers of the cluster and of the node."))
)]
pub async fn stats_of(
    State(state): State<AppState>,
    Path(node): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, PURPOSE, (&uri, Some(&node), "_all")).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_forecast/{nodeId}/stats/{stats}`: only these numbers.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/{nodeId}/stats/{stats}",
    params(
        ("nodeId" = String, Path, description = "The id of a node, or several with commas."),
        ("stats" = String, Path, description = "The names of the numbers, separated by commas.")
    ),
    responses((status = 200, description = "The numbers."),
        (status = 400, description = "There is no such number."))
)]
pub async fn stats_part_of(
    State(state): State<AppState>,
    Path((node, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, PURPOSE, (&uri, Some(&node), &names)).await?;
    Ok(render::json(&shown, pretty))
}
