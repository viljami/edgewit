//! The routes of the aliases.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::forms;
use crate::{documented, state::AppState};

/// `_alias` and `_aliases`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(super::get_aliases, super::update),
        ))
        .routes(documented(
            &[Method::POST, Method::PUT],
            routes!(forms::put_named_plural),
        ))
        .routes(documented(
            &[
                Method::GET,
                Method::HEAD,
                Method::PUT,
                Method::POST,
                Method::DELETE,
            ],
            routes!(
                super::get,
                super::head,
                super::put,
                super::post,
                super::delete
            ),
        ))
        .routes(documented(
            &[Method::DELETE, Method::POST, Method::PUT],
            routes!(forms::put_plural, forms::delete_plural),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(super::get_all, forms::put_alone),
        ))
        .routes(documented(
            &[Method::GET, Method::HEAD, Method::POST, Method::PUT],
            routes!(super::get_named, super::head_named, forms::put_named),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(super::get_of_index, forms::put_of_index),
        ))
        .routes(documented(
            &[Method::PUT],
            routes!(forms::put_of_index_plural),
        ))
}
