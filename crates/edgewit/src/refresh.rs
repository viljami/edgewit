//! `GET` and `POST /{index}/_refresh` (spec §3 D6): makes every acknowledged write searchable.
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
    refresh(engine, &Method::POST, index, &uri, &query).await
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
    refresh(engine, &Method::GET, index, &uri, &query).await
}

async fn refresh(
    engine: Arc<Engine>,
    method: &Method,
    index: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    reject_path(method, uri.path(), &index)?;
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let refreshed = blocking(move || engine.refresh(&index)).await?;
    let total: u64 = refreshed
        .iter()
        .map(|meta| 1 + u64::from(meta.settings.number_of_replicas))
        .sum();
    let body = json!({"_shards": {"total": total, "successful": refreshed.len(), "failed": 0}});
    Ok(render::json(&body, pretty))
}
