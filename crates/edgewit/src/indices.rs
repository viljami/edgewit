//! `PUT /{index}` for one exact name and `GET /{index}` for a multi-target expression (ADR 0005).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>

use std::sync::Arc;

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    error::IndexError,
};
use serde_json::{Map, json};

use crate::{
    error::{self, OpenSearchError},
    params, render,
};

/// Accepted and ignored (ADR 0002): a single node has no shards to wait for.
const CREATE_PARAMS: &[&str] = &[
    "timeout",
    "cluster_manager_timeout",
    "wait_for_active_shards",
];

/// Handles `PUT /{index}`. The 200 is sent only after the catalog commit returned. The body is not read yet.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty` or an existing index; a 500 when the commit fails.
#[utoipa::path(
    put,
    path = "/{index}",
    params(("index" = String, Path, description = "The name of the index to create.")),
    responses((status = 200, description = "The index was created.", content_type = "application/json"))
)]
pub async fn create(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, CREATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let body = json!({ "acknowledged": true, "shards_acknowledged": true, "index": index });
    blocking(move || catalog.create(IndexMeta::new(&index)?)).await?;
    Ok(render::json(&body, pretty))
}

/// Handles `GET /{index}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`; a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The indices' aliases, mappings and settings.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let path = uri.path();

    reject_path(&Method::GET, path)?;

    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let indices = blocking(move || {
        let names = catalog.resolve(&index)?;
        Ok(names
            .iter()
            .filter_map(|name| catalog.get(name))
            .collect::<Vec<_>>())
    })
    .await?;

    let body: Map<_, _> = indices
        .iter()
        .map(|meta| (meta.name.clone(), edgewit_core::render::index(meta)))
        .collect();
    Ok(render::json(&body.into(), pretty))
}

/// Handles `HEAD /{index}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter; a 404 when the index does not exist.
#[utoipa::path(
    head,
    path = "/{index}",
    params(("index" = String, Path, description = "The name of the index.")),
    responses((status = 200, description = "The index's aliases, mappings and settings.", content_type = "application/json"))
)]
pub async fn head(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let path = uri.path();

    reject_path(&Method::HEAD, path)
        .map_err(|_| (StatusCode::BAD_REQUEST, Json("")).into_response())?;

    if path.starts_with("/_") {
        return Err((StatusCode::BAD_REQUEST, Json("")).into_response());
    }

    params::check(&uri, &query, &[])?;
    if blocking(move || {
        catalog
            .get(&index)
            .ok_or_else(|| IndexError::not_found(&index))
    })
    .await
    .is_ok()
    {
        Ok(Body::empty().into_response())
    } else {
        Err((StatusCode::NOT_FOUND, Json("")).into_response())
    }
}

fn reject_path(method: &Method, path: &str) -> Result<(), Response> {
    if path.contains('%') || path.contains('\'') || path.contains('"') {
        Err(error::no_handler_sync(
            method,
            &Uri::builder().path_and_query(path).build().unwrap(),
        )
        .into())
    } else {
        Ok(())
    }
}

/// Runs a catalog call off the runtime threads, since a change holds the catalog lock through an fsync (ADR 0005).
async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> Result<T, IndexError> + Send + 'static,
) -> Result<T, OpenSearchError> {
    match tokio::task::spawn_blocking(call).await {
        Ok(result) => result.map_err(OpenSearchError::from),
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}
