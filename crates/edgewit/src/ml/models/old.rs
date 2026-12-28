//! The names that the requests for models had first: `_upload`, `_load` and `_unload`. OpenSearch still knows them.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};

use super::{Params, deploy, register, undeploy, undeploy_many};
use crate::state::AppState;

/// Handles `POST /_plugins/_ml/models/_upload`: the old name of `_register`.
///
/// # Errors
///
/// Those of `_register`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_upload",
    responses((status = 200, description = "As `_register`."), (status = 400, description = "It cannot be used."))
)]
pub async fn upload(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    register(state, uri, query, body).await
}

/// Handles `POST /_plugins/_ml/models/{id}/_load`: the old name of `_deploy`.
///
/// # Errors
///
/// Those of `_deploy`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_load",
    params(("id" = String, Path, description = "The model.")),
    responses((status = 200, description = "As `_deploy`."), (status = 404, description = "No such model."))
)]
pub async fn load(
    state: State<AppState>,
    id: Path<String>,
    uri: Uri,
    query: Query<Params>,
) -> Result<Response, Response> {
    deploy(state, id, uri, query).await
}

/// Handles `POST /_plugins/_ml/models/{id}/_unload`: the old name of `_undeploy`.
///
/// # Errors
///
/// Those of `_undeploy`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_unload",
    params(("id" = String, Path, description = "The model.")),
    responses((status = 200, description = "As `_undeploy`."), (status = 404, description = "No such model."))
)]
pub async fn unload(
    state: State<AppState>,
    id: Path<String>,
    uri: Uri,
    query: Query<Params>,
) -> Result<Response, Response> {
    undeploy(state, id, uri, query).await
}

/// Handles `POST /_plugins/_ml/models/_unload`: the old name of `_undeploy` for several models.
///
/// # Errors
///
/// Those of `_undeploy`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_unload",
    responses((status = 200, description = "As `_undeploy`."), (status = 400, description = "It names no model."))
)]
pub async fn unload_many(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    undeploy_many(state, uri, query, body).await
}
