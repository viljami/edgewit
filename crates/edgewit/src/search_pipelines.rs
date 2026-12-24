//! Search pipelines (ADR 0228): `PUT|GET|DELETE /_search/pipeline/{id}` and `GET /_search/pipeline`. Searches run them
//! through [`crate::search::piped`].
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/creating-search-pipeline/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::{Value, json};

use crate::{error::OpenSearchError, indices::blocking, ingest, params, render};

/// `cluster_manager_timeout` is that of [`crate::manager_timeout`].
const WRITE_PARAMS: &[&str] = &["cluster_manager_timeout", "timeout"];
const GET_PARAMS: &[&str] = &["cluster_manager_timeout"];

type Params = Query<Vec<(String, String)>>;

/// Handles `PUT /_search/pipeline/{id}`: creates or replaces the pipeline.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a body it refuses, and a 400 for a processor that Edgewit does not have.
#[utoipa::path(
    put,
    path = "/_search/pipeline/{id}",
    params(("id" = String, Path, description = "The pipeline's id.")),
    responses((status = 200, description = "The pipeline was stored.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, WRITE_PARAMS)?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    let body = ingest::body(&body).map_err(OpenSearchError::from)?;
    blocking(move || engine.search_pipelines().put(&id, body)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_search/pipeline/{id}`: `id` is a comma list of ids and `*` globs. A missing id is left out; when none is
/// found the answer is a 404 with `{}`, as in OpenSearch.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_search/pipeline/{id}",
    params(("id" = String, Path, description = "Pipeline ids or `*` globs.")),
    responses(
        (status = 200, description = "The pipelines by id.", content_type = "application/json"),
        (status = 404, description = "None matches.", content_type = "application/json")
    )
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, Some(id)).await
}

/// Handles `GET /_search/pipeline`: every pipeline.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_search/pipeline",
    responses((status = 200, description = "Every pipeline by id.", content_type = "application/json"))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, None).await
}

async fn list(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    ids: Option<String>,
) -> Result<Response, Response> {
    params::check(uri, query, GET_PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let is_named = ids.is_some();
    let found = blocking(move || engine.search_pipelines().get(ids.as_deref())).await?;
    let is_missing = is_named && found.is_empty();
    let mut answer = render::json(&Value::Object(found), pretty);
    if is_missing {
        *answer.status_mut() = StatusCode::NOT_FOUND;
    }
    Ok(answer)
}

/// Handles `DELETE /_search/pipeline/{id}`: `id` is one id or a `*` glob.
///
/// # Errors
///
/// 404 `resource_not_found_exception` when nothing matches.
#[utoipa::path(
    delete,
    path = "/_search/pipeline/{id}",
    params(("id" = String, Path, description = "A pipeline's id, or a `*` glob.")),
    responses((status = 200, description = "The pipelines were deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, WRITE_PARAMS)?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || engine.search_pipelines().delete(&id)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
