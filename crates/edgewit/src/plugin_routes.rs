//! The index-management plugin's routes: rollups (ADR 0013), ISM (ADR 0016) and snapshot management (ADR 0072).

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, ism, rollups, sm, state::AppState};

/// `_plugins/_rollup`, `_plugins/_ism` and `_plugins/_sm`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(rollups::list)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(rollups::get, rollups::put, rollups::delete),
        ))
        .routes(documented(&[Method::POST], routes!(rollups::start)))
        .routes(documented(&[Method::POST], routes!(rollups::stop)))
        .routes(documented(&[Method::GET], routes!(rollups::explain)))
        .routes(documented(&[Method::GET], routes!(sm::list)))
        .routes(documented(
            &[Method::GET, Method::POST, Method::PUT, Method::DELETE],
            routes!(sm::get, sm::create, sm::update, sm::delete),
        ))
        .routes(documented(&[Method::POST], routes!(sm::start)))
        .routes(documented(&[Method::POST], routes!(sm::stop)))
        .routes(documented(&[Method::GET], routes!(sm::explain)))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(ism::list_policies, ism::nameless::put_policy),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(ism::get_policy, ism::put_policy, ism::delete_policy),
        ))
        .routes(documented(&[Method::POST], routes!(ism::add)))
        .routes(documented(&[Method::POST], routes!(ism::nameless::add)))
        .routes(documented(&[Method::POST], routes!(ism::remove)))
        .routes(documented(&[Method::POST], routes!(ism::nameless::remove)))
        .routes(documented(&[Method::POST], routes!(ism::change_policy)))
        .routes(documented(
            &[Method::POST],
            routes!(ism::nameless::change_policy),
        ))
        .routes(documented(&[Method::POST], routes!(ism::retry)))
        .routes(documented(&[Method::POST], routes!(ism::nameless::retry)))
        .routes(documented(&[Method::POST], routes!(ism::simulate)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(ism::explain_all, ism::explain_all_kept),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(ism::explain, ism::explain_some_kept),
        ))
}
