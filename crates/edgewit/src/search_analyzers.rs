//! `_plugins/_refresh_search_analyzers` (ADR 0397): the updateable analyzers of indices read their files again, without
//! closing the indices.
//! <https://docs.opensearch.org/3.10/im-plugin/refresh-analyzer/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;

use crate::{
    copies,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

/// Handles `POST /_plugins/_refresh_search_analyzers/{index}`.
///
/// # Errors
///
/// 400 for a parameter or a closed index, 404 when a concrete name does not exist.
#[utoipa::path(
    post,
    path = "/_plugins/_refresh_search_analyzers/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The analyzers that read their files again, by index; `_shards` counts the copies."))
)]
pub async fn refresh(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let index = crate::wildcards::open_by_default(&query, &index);
    let refreshed = blocking(move || engine.refresh_analyzers(&index)).await?;
    Ok(copies::answer(refreshed, copies::Style::Analyzers, pretty))
}

/// Handles `POST /_plugins/_refresh_search_analyzers`, which names no index.
///
/// # Errors
///
/// Always OpenSearch's 400.
#[utoipa::path(
    post,
    path = "/_plugins/_refresh_search_analyzers",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn nameless() -> Response {
    OpenSearchError::illegal_argument("Missing indices").into()
}
