//! Edgewit HTTP server: the axum router shared by the binary and the integration tests (ADR 0001).

pub mod info;
pub mod render;

use axum::{Router, routing::get};

/// The router with every route Edgewit serves.
pub fn app() -> Router {
    Router::new().route("/", get(info::root))
}
