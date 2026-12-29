//! The routes in the `OpenAPI` document, each with the structured 405 for a method it does not take (ADR 0002).

use std::cell::RefCell;

use axum::{
    Router,
    http::{Method, Uri},
    routing::MethodRouter,
};
use utoipa::openapi::path::Paths;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

use crate::{error, state::AppState};

/// Routes with their paths.
type Routes = Vec<(String, MethodRouter<AppState>)>;

thread_local! {
    /// The routes that this thread builds without what documents them.
    static BARE: RefCell<Option<Routes>> = const { RefCell::new(None) };
}

/// The routes that `build` makes, for a server. What documents them takes 7 MB, which a node would keep from its start,
/// so each route is parted from it at once.
pub(crate) fn only_served(build: impl FnOnce() -> OpenApiRouter<AppState>) -> Router<AppState> {
    let (rest, routes) = bare(build);
    routes
        .into_iter()
        .fold(Router::from(rest), |router, (path, route)| {
            router.route(&path, route)
        })
}

/// What `build` makes: its routes that are [`documented`], and the router with the others.
fn bare(build: impl FnOnce() -> OpenApiRouter<AppState>) -> (OpenApiRouter<AppState>, Routes) {
    let before = BARE.replace(Some(Routes::new()));
    let rest = build();
    let routes = BARE.replace(before).unwrap_or_default();
    (rest, routes)
}

/// A documented route that answers any method but `allowed` with the structured 405.
pub(crate) fn documented(
    allowed: &'static [Method],
    (schemas, paths, router): UtoipaMethodRouter<AppState>,
) -> UtoipaMethodRouter<AppState> {
    let router = only(allowed, router);
    BARE.with_borrow_mut(|bare| {
        let Some(bare) = bare else {
            return (schemas, paths, router);
        };
        let named = paths.paths.into_keys();
        bare.extend(named.map(|path| (path, router.clone())));
        (Vec::new(), Paths::new(), MethodRouter::new())
    })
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
