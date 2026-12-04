//! Edgewit HTTP server: the axum router shared by the binary and the integration tests (ADR 0001).

pub mod config;
pub mod error;
pub mod health;
pub mod info;
pub mod params;
pub mod render;
mod serve;

pub use serve::serve;

use axum::{
    Router,
    handler::Handler,
    http::{Method, Uri},
    routing::{MethodFilter, MethodRouter},
};

/// The router with every route Edgewit serves, and the structured-error fallbacks (ADR 0002).
pub fn app() -> Router {
    Router::new()
        .route("/", methods(&[Method::GET, Method::HEAD], info::root))
        .route("/_cluster/health", methods(&[Method::GET], health::health))
        .fallback(error::no_handler)
}

/// `handler` for each of `allowed`, and a 405 listing exactly `allowed` for any other method. The list comes from
/// here, not from axum's `Allow` header, which adds `HEAD` to every `GET` route.
fn methods<H, T>(allowed: &'static [Method], handler: H) -> MethodRouter
where
    H: Handler<T, ()>,
    T: 'static,
{
    let filter = allowed
        .iter()
        .map(|method| MethodFilter::try_from(method.clone()).expect("a standard HTTP method"))
        .reduce(MethodFilter::or)
        .expect("at least one method");
    MethodRouter::new()
        .on(filter, handler)
        .fallback(move |method: Method, uri: Uri| async move {
            error::method_not_allowed(allowed, &method, &uri)
        })
}
