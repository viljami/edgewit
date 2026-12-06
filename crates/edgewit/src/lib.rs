//! Edgewit HTTP server: the axum router shared by the binary and the integration tests (ADR 0001).

pub mod config;
pub mod error;
pub mod health;
pub mod info;
pub mod logging;
pub mod openapi;
pub mod params;
pub mod render;
mod serve;
pub mod shutdown;

pub use serve::serve;

use axum::{
    Router,
    http::{Method, Uri},
    routing::{MethodRouter, get},
};
use utoipa::OpenApi;
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouter},
    routes,
};

/// The router with every route Edgewit serves, and the structured-error fallbacks (ADR 0002).
pub fn app() -> Router {
    Router::from(documented_routes())
        .route(
            "/_edgewit/docs/{*file}",
            only(&[Method::GET], get(openapi::asset)),
        )
        .fallback(error::no_handler)
}

/// The routes listed in the `OpenAPI` document (ADR 0004). Each `allowed` list matches its handler's `#[utoipa::path]`.
fn documented_routes() -> OpenApiRouter {
    OpenApiRouter::with_openapi(openapi::ApiDoc::openapi())
        .routes(documented(
            &[Method::GET, Method::HEAD],
            routes!(info::root),
        ))
        .routes(documented(&[Method::GET], routes!(health::health)))
        .routes(documented(&[Method::GET], routes!(openapi::document)))
        .routes(documented(&[Method::GET], routes!(openapi::docs)))
}

/// A documented route that answers any method but `allowed` with the structured 405.
fn documented(
    allowed: &'static [Method],
    (schemas, paths, router): UtoipaMethodRouter,
) -> UtoipaMethodRouter {
    (schemas, paths, only(allowed, router))
}

/// `router`, with a 405 listing exactly `allowed` for any other method. The list comes from here, not from axum's
/// `Allow` header, which adds `HEAD` to every `GET` route.
fn only(allowed: &'static [Method], router: MethodRouter) -> MethodRouter {
    router.fallback(move |method: Method, uri: Uri| async move {
        error::method_not_allowed(allowed, &method, &uri)
    })
}
