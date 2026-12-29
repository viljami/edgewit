//! The routes in the `OpenAPI` document, each with the structured 405 for a method it does not take (ADR 0002).

use std::cell::Cell;

use axum::{
    http::{Method, Uri},
    routing::MethodRouter,
};
use utoipa::openapi::path::PathItem;
use utoipa_axum::router::UtoipaMethodRouter;

use crate::{error, state::AppState};

thread_local! {
    /// Whether the routes that this thread builds are only served, and nobody reads their documentation.
    static IS_ONLY_SERVED: Cell<bool> = const { Cell::new(false) };
}

/// The routes that `build` makes, without what documents them: that takes 7 MB, which a node would keep from its start.
pub(crate) fn only_served<T>(build: impl FnOnce() -> T) -> T {
    let before = IS_ONLY_SERVED.replace(true);
    let routes = build();
    IS_ONLY_SERVED.set(before);
    routes
}

/// A documented route that answers any method but `allowed` with the structured 405.
pub(crate) fn documented(
    allowed: &'static [Method],
    (mut schemas, mut paths, router): UtoipaMethodRouter<AppState>,
) -> UtoipaMethodRouter<AppState> {
    if IS_ONLY_SERVED.get() {
        schemas = Vec::new();
        for item in paths.paths.values_mut() {
            *item = PathItem::default();
        }
    }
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

#[cfg(test)]
mod tests;
