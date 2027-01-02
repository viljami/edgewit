//! Which entities are expected to have the highest or lowest values. The forecasts themselves are in an index that any
//! search reads.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_detector::top_forecasts::{TopForecasts, Wanted};
use serde_json::json;

use super::{PURPOSE, Params, Who};
use crate::{
    detectors::{access::Access, checked, parse, store, user},
    error::OpenSearchError,
    internal, render,
    state::AppState,
};

/// Handles `GET /_plugins/_forecast/forecasters/{id}/results/_topForecasts`: the entities with the highest or lowest
/// forecasts, or with the surest or vaguest ones.
///
/// # Errors
///
/// 400 for a forecaster without categories or a body that cannot be used, and 404 without the id or such forecasts.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/{id}/results/_topForecasts",
    params(
        ("id" = String, Path, description = "The forecaster.")
    ),
    responses((status = 200, description = "The `buckets`, one for each entity."),
        (status = 404, description = "No such forecaster, or no such forecasts."))
)]
pub async fn top(
    State(state): State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body)?;
    let wanted = Wanted::parse(&body).map_err(OpenSearchError::from)?;
    internal::check_reach(&state.node, &body)?;
    let stored = store::read(&state.node, PURPOSE).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    let forecaster = entry.definition().map_err(OpenSearchError::from)?;
    let trial = entry.past.as_ref().map(|task| task.id.as_str());
    let top = TopForecasts::new(wanted, (&id, &forecaster), trial);
    let top = top.map_err(OpenSearchError::from)?;
    let user = if forecaster.result_index.is_some() {
        user(&state.node, caller)?
    } else {
        None
    };
    let access = Access::to(PURPOSE, (&state.engine, &state.node), user);
    let access = access.map_err(OpenSearchError::from)?;
    let answer = access.results_of(&forecaster, &top.search()).await;
    let buckets = top.buckets(&answer.map_err(OpenSearchError::from)?);
    let buckets = buckets.map_err(OpenSearchError::from)?;
    Ok(render::json(&json!({"buckets": buckets}), pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/{id}/results/_topForecasts`: that of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/{id}/results/_topForecasts",
    params(
        ("id" = String, Path, description = "The forecaster.")
    ),
    responses((status = 200, description = "The `buckets`, one for each entity."),
        (status = 404, description = "No such forecaster, or no such forecasts."))
)]
pub async fn top_post(
    state: State<AppState>,
    caller: Who,
    path: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    top(state, caller, path, uri, query, body).await
}
