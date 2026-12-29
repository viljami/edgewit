//! `POST /_snapshot/{repository}/_cleanup` (ADR 0064): removes the document chunks of an `fs` repository that no
//! snapshot lists, such as those an interrupted snapshot left. Every node sees the same directory, so in a cluster
//! the node asked does it.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/cleanup-snapshot-repository/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, snapshot::blobs};
use serde_json::json;

use crate::{indices::blocking, params, render};

/// Handles `POST /_snapshot/{repository}/_cleanup`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository, 500 when the repository cannot be read.
#[utoipa::path(
    post,
    path = "/_snapshot/{repository}/_cleanup",
    params(("repository" = String, Path, description = "The repository's name.")),
    responses((status = 200, description = "What was removed.", content_type = "application/json"))
)]
pub async fn cleanup(
    State(engine): State<Arc<Engine>>,
    Path(repository): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &["cluster_manager_timeout", "master_timeout", "timeout"],
    )?;
    params::time_value(&query, "cluster_manager_timeout")?;
    params::time_value(&query, "master_timeout")?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    let freed = blocking(move || {
        engine
            .repositories()
            .check_writable(&repository, "run cleanup on")?;
        let (_, location) = engine.repositories().get(&repository)?;
        Ok(blobs::collect_garbage(&location, blobs::GRACE)?)
    })
    .await?;
    Ok(render::json(
        &json!({"results": {"deleted_bytes": freed.bytes, "deleted_blobs": freed.blobs}}),
        pretty,
    ))
}
