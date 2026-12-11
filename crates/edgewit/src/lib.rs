//! Edgewit HTTP server: the axum router shared by the binary and the integration tests (ADR 0001).

pub mod cat;
pub mod config;
pub mod error;
pub mod health;
pub mod indices;
pub mod info;
pub mod logging;
pub mod mappings;
pub mod openapi;
pub mod params;
pub mod render;
mod serve;
pub mod shutdown;

pub use serve::serve;

use std::sync::Arc;

use axum::{
    Router,
    http::{Method, Uri},
    routing::{MethodRouter, get},
};
use edgewit_core::catalog::Catalog;
use utoipa::OpenApi;
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouter},
    routes,
};

/// The router with every route Edgewit serves, and the structured-error fallbacks (ADR 0002). Handlers reach the
/// catalog as axum state (ADR 0005).
pub fn app(catalog: Arc<Catalog>) -> Router {
    Router::from(documented_routes())
        .route(
            "/_edgewit/docs/{*file}",
            only(&[Method::GET], get(openapi::asset)),
        )
        .fallback(error::no_handler)
        .with_state(catalog)
}

/// The routes listed in the `OpenAPI` document (ADR 0004). Each `allowed` list matches its handler's `#[utoipa::path]`.
fn documented_routes() -> OpenApiRouter<Arc<Catalog>> {
    OpenApiRouter::with_openapi(openapi::ApiDoc::openapi())
        .routes(documented(
            &[Method::GET, Method::HEAD],
            routes!(info::root),
        ))
        .routes(documented(&[Method::GET], routes!(health::health)))
        .routes(documented(
            &[Method::GET, Method::HEAD, Method::PUT, Method::DELETE],
            routes!(
                indices::get,
                indices::head,
                indices::create,
                indices::delete
            ),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(mappings::get, mappings::put),
        ))
        .routes(documented(&[Method::GET], routes!(cat::all)))
        .routes(documented(&[Method::GET], routes!(cat::some)))
        .routes(documented(&[Method::GET], routes!(openapi::document)))
        .routes(documented(&[Method::GET], routes!(openapi::docs)))
}

/// A documented route that answers any method but `allowed` with the structured 405.
fn documented(
    allowed: &'static [Method],
    (schemas, paths, router): UtoipaMethodRouter<Arc<Catalog>>,
) -> UtoipaMethodRouter<Arc<Catalog>> {
    (schemas, paths, only(allowed, router))
}

/// `router`, with a 405 listing exactly `allowed` for any other method. The list comes from here, not from axum's
/// `Allow` header, which adds `HEAD` to every `GET` route.
fn only(
    allowed: &'static [Method],
    router: MethodRouter<Arc<Catalog>>,
) -> MethodRouter<Arc<Catalog>> {
    router.fallback(move |method: Method, uri: Uri| async move {
        error::method_not_allowed(allowed, &method, &uri)
    })
}
