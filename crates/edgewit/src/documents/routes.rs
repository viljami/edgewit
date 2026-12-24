//! The routes of the document APIs.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, documents, state::AppState};

/// Adds the routes that read and write one document to `router`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[
                Method::GET,
                Method::HEAD,
                Method::PUT,
                Method::POST,
                Method::DELETE,
            ],
            routes!(
                documents::read::get,
                documents::read::head,
                documents::put,
                documents::post,
                documents::delete
            ),
        ))
        .routes(documented(
            &[Method::GET, Method::HEAD],
            routes!(documents::read::source::get, documents::read::source::head),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(documents::post_auto_id),
        ))
        .routes(documented(
            &[Method::PUT, Method::POST],
            routes!(documents::create_put, documents::create_post),
        ))
}
