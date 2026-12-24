//! The routes in the `OpenAPI` document, each with the structured 405 for a method it does not take (ADR 0002).

use axum::{
    http::{Method, Uri},
    routing::MethodRouter,
};
use utoipa_axum::router::UtoipaMethodRouter;

use crate::{error, state::AppState};

/// A documented route that answers any method but `allowed` with the structured 405.
pub(crate) fn documented(
    allowed: &'static [Method],
    (schemas, paths, router): UtoipaMethodRouter<AppState>,
) -> UtoipaMethodRouter<AppState> {
    (schemas, paths, only(allowed, router))
}

/// `router`, with a 405 listing exactly `allowed` for any other method. The list comes from here, not from axum's
/// `Allow` header, which adds `HEAD` to every `GET` route.
pub(crate) fn only(
    allowed: &'static [Method],
    router: MethodRouter<AppState>,
) -> MethodRouter<AppState> {
    router.fallback(move |method: Method, uri: Uri| async move {
        error::method_not_allowed(allowed, &method, &uri)
    })
}
