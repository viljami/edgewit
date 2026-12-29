//! `POST /_snapshot/{repository}/_verify` (ADR 0065): each node writes a file into the repository, reads it back and
//! removes it, as OpenSearch's verification does, and the answer names the nodes that could. In a cluster every node
//! checks the shared directory ([`crate::cluster::verify`]).
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/verify-snapshot-repository/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::json;

use crate::{indices::blocking, node::Node, params, render};

/// Handles `POST /_snapshot/{repository}/_verify` on this node.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository, 500 `repository_verification_exception` when this node
/// cannot write to the repository and read the file back.
#[utoipa::path(
    post,
    path = "/_snapshot/{repository}/_verify",
    params(("repository" = String, Path, description = "The repository's name.")),
    responses((status = 200, description = "The nodes that verified the repository.", content_type = "application/json"))
)]
pub async fn verify(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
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
    let id = node.id.clone();
    blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        // Nothing is written into it, not even to see whether that works.
        if engine.repositories().is_read_only(&repository)? {
            return Ok(());
        }
        check(&location, &id).map_err(|err| {
            IndexError::of(
                ErrorKind::RepositoryVerificationException,
                format!("[{repository}] store location [{}] is not accessible on the node [{id}]: {err}", location.location()),
            )
        })
    })
    .await?;
    Ok(render::json(
        &json!({"nodes": {node.id.clone(): {"name": node.name}}}),
        pretty,
    ))
}

/// Writes a file into `location`, reads it back and removes it.
fn check(location: &dyn Store, node: &str) -> std::io::Result<()> {
    let dir = format!("tests-{}", edgewit_core::id::generate()?);
    let key = format!("{dir}/data-{node}.dat");
    let written = edgewit_core::id::generate()?;
    let checked = location
        .write(&key, written.as_bytes())
        .and_then(|()| location.read(&key))
        .and_then(|read| {
            if read.as_deref() == Some(written.as_bytes()) {
                Ok(())
            } else {
                Err(std::io::Error::other("the file read back differs"))
            }
        });
    location.remove_all(&dir)?;
    checked
}
