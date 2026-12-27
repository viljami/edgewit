//! The API of the tools that agents can have: `_plugins/_ml/tools`.

use axum::{
    extract::{Path, Query},
    http::Uri,
    response::Response,
};
use edgewit_agents::catalog::{self, Entry};
use serde_json::Value;

use crate::{
    error::OpenSearchError,
    ml::{Params, checked},
    render,
};
use edgewit_ml::Refusal;

/// Handles `GET /_plugins/_ml/tools`: the tools.
///
/// # Errors
///
/// 400 for a parameter that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/tools",
    responses((status = 200, description = "The tools that agents can have."))
)]
pub async fn all(uri: Uri, Query(query): Query<Params>) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let tools: Value = catalog::all().iter().map(Entry::listed).collect();
    Ok(render::json(&tools, pretty))
}

/// Handles `GET /_plugins/_ml/tools/{name}`: a tool.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/tools/{name}",
    params(("name" = String, Path, description = "The type of the tool.")),
    responses(
        (status = 200, description = "The tool."),
        (status = 404, description = "No such tool.")
    )
)]
pub async fn one(
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let found = catalog::find(&name).ok_or_else(|| {
        let reason = format!("Failed to find tool information with the provided tool name: {name}");
        OpenSearchError::from(Refusal::status(404, reason))
    })?;
    Ok(render::json(&found.show(), pretty))
}
