//! `_validate` and `_suggest`: whether a forecaster could be made, and what suits its documents.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};

use super::{PURPOSE, Params, Who};
use crate::{
    detectors::{advise, checked, validate::answer},
    render,
    state::AppState,
};

/// Handles `POST /_plugins/_forecast/forecasters/_validate`: whether the forecaster in the body could be made.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/_validate",
    responses((status = 200, description = "`{}`, or what is wrong with the forecaster."))
)]
pub async fn validate(
    state: State<AppState>,
    caller: Who,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    validate_part(state, caller, Path("forecaster".into()), uri, query, body).await
}

/// Handles `POST /_plugins/_forecast/forecasters/_validate/{types}`: with `model`, also whether the documents are enough
/// to learn from.
///
/// # Errors
///
/// 400 for a body that cannot be read, 500 for another type.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/_validate/{types}",
    params(("types" = String, Path, description = "`forecaster` or `model`, or both with a comma.")),
    responses((status = 200, description = "`{}`, or what is wrong with the forecaster or its model."))
)]
pub async fn validate_part(
    State(state): State<AppState>,
    caller: Who,
    Path(types): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = answer(&state, PURPOSE, caller, (&types, &body)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_forecast/forecasters/_suggest/{types}`: what suits the documents of the forecaster in the
/// body: `forecast_interval`, `horizon`, `history` or `window_delay`, or several of them with commas.
///
/// # Errors
///
/// 400 for a forecaster that cannot be read or no such type, 500 when there is nothing to suggest.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters/_suggest/{types}",
    params((
        "types" = String,
        Path,
        description = "`forecast_interval`, `horizon`, `history` or `window_delay`, with commas."
    )),
    responses(
        (status = 200, description = "An `interval`, a `horizon`, a `history` or a `windowDelay`."),
        (status = 400, description = "A forecaster that cannot be read, or no such type."),
        (status = 500, description = "There are no documents to look at.")
    )
)]
pub async fn suggest(
    State(state): State<AppState>,
    caller: Who,
    Path(types): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = advise::suggested(&state, PURPOSE, caller, (&types, &body)).await?;
    Ok(render::json(&answer, pretty))
}
