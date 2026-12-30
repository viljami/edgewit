//! `GET /favicon.ico`: the icon that a browser shows beside the address of the node. OpenSearch answers it with its own.

use axum::{
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
};

/// The path, which is open to everyone, as in OpenSearch: a browser asks without the user's password.
pub(crate) const PATH: &str = "/favicon.ico";

const ICON: &[u8] = include_bytes!("favicon.ico");

/// Handles `GET /favicon.ico`.
#[utoipa::path(
    get,
    path = "/favicon.ico",
    responses((status = 200, description = "The icon.", content_type = "image/x-icon"))
)]
pub async fn icon() -> Response {
    ([(CONTENT_TYPE, "image/x-icon")], ICON).into_response()
}
