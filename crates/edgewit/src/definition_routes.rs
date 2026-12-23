//! The routes of what indices are made with: component and legacy templates, ingest pipelines and synonyms sets.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{component_templates, documented, ingest, legacy_templates, state::AppState, synonyms};

/// `_component_template`, `_template`, `_ingest` and `_synonyms`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[
                Method::PUT,
                Method::POST,
                Method::GET,
                Method::HEAD,
                Method::DELETE,
            ],
            routes!(
                component_templates::put,
                component_templates::get,
                component_templates::head,
                component_templates::delete
            ),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(component_templates::get_all),
        ))
        .routes(documented(
            &[
                Method::PUT,
                Method::POST,
                Method::GET,
                Method::HEAD,
                Method::DELETE,
            ],
            routes!(
                legacy_templates::put,
                legacy_templates::post,
                legacy_templates::get,
                legacy_templates::head,
                legacy_templates::delete
            ),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(legacy_templates::get_all),
        ))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(ingest::put, ingest::get, ingest::delete),
        ))
        .routes(documented(&[Method::GET], routes!(ingest::get_all)))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(synonyms::put, synonyms::get, synonyms::delete),
        ))
        .routes(documented(&[Method::GET], routes!(synonyms::get_all)))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(
                synonyms::put_rule,
                synonyms::get_rule,
                synonyms::delete_rule
            ),
        ))
        .routes(documented(&[Method::GET], routes!(ingest::grok_patterns)))
        .routes(documented(
            &[Method::POST, Method::GET],
            routes!(ingest::simulate::stored),
        ))
        .routes(documented(
            &[Method::POST, Method::GET],
            routes!(ingest::simulate::inline),
        ))
}
