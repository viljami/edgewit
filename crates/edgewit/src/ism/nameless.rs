//! Requests of the ISM API that lack the index or the policy they are about. The plugin has a handler for each, which only
//! says so.

use axum::response::{IntoResponse, Response};

use crate::error::OpenSearchError;

fn lacks(what: &str) -> Response {
    OpenSearchError::illegal_argument(format!("Missing {what}")).into_response()
}

/// Handles `POST /_plugins/_ism/add`.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/add",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn add() -> Response {
    lacks("indices")
}

/// Handles `POST /_plugins/_ism/remove`.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/remove",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn remove() -> Response {
    lacks("indices")
}

/// Handles `POST /_plugins/_ism/retry`.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/retry",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn retry() -> Response {
    lacks("indices")
}

/// Handles `POST /_plugins/_ism/change_policy`.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/change_policy",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn change_policy() -> Response {
    lacks("index")
}

/// Handles `PUT /_plugins/_ism/policies`.
#[utoipa::path(
    put,
    path = "/_plugins/_ism/policies",
    responses((status = 400, description = "The path names no policy id."))
)]
pub async fn put_policy() -> Response {
    lacks("policy ID")
}
