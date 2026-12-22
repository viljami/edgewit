//! `GET` and `POST /_refresh` and `/{index}/_refresh` (spec §3 D6): makes every acknowledged write searchable.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/refresh/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::json;

use crate::{
    indices::{blocking, reject_path},
    params, render,
};

/// Handles `POST /_refresh`: every index, like `POST /_all/_refresh`.
///
/// # Errors
///
/// 400 for a bad parameter, 503 during recovery.
#[utoipa::path(
    post,
    path = "/_refresh",
    responses((status = 200, description = "Refreshed; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn post_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    refresh(engine, &Method::POST, None, &uri, &query).await
}

/// Handles `GET /_refresh`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_refresh`.
#[utoipa::path(
    get,
    path = "/_refresh",
    responses((status = 200, description = "Refreshed; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    refresh(engine, &Method::GET, None, &uri, &query).await
}

/// Handles `POST /{index}/_refresh` for a multi-target expression.
///
/// # Errors
///
/// 400 for a bad parameter, 404 when a concrete name does not exist, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_refresh",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "Refreshed; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    refresh(engine, &Method::POST, Some(index), &uri, &query).await
}

/// Handles `GET /{index}/_refresh`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /{index}/_refresh`.
#[utoipa::path(
    get,
    path = "/{index}/_refresh",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "Refreshed; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    refresh(engine, &Method::GET, Some(index), &uri, &query).await
}

async fn refresh(
    engine: Arc<Engine>,
    method: &Method,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if let Some(index) = &index {
        reject_path(method, uri.path(), index)?;
    }
    let index = index.unwrap_or_else(|| "_all".to_owned());
    params::check(uri, query, &[params::EXPAND_WILDCARDS])?;
    let pretty = render::is_pretty(query)?;
    let refreshed = blocking(move || engine.refresh(&index)).await?;
    Ok(render::json(&shards_of(&refreshed), pretty))
}

/// The answer of a call that ran on every primary of `indices`: `_shards` counts every copy, and the primaries as
/// successful, as OpenSearch counts a single node's unassigned replicas.
pub(crate) fn shards_of(indices: &[edgewit_core::catalog::IndexMeta]) -> serde_json::Value {
    let primaries =
        |meta: &edgewit_core::catalog::IndexMeta| u64::from(meta.settings.number_of_shards);
    let total: u64 = indices
        .iter()
        .map(|meta| primaries(meta) * (1 + u64::from(meta.settings.number_of_replicas)))
        .sum();
    let successful: u64 = indices.iter().map(primaries).sum();
    json!({"_shards": {"total": total, "successful": successful, "failed": 0}})
}
