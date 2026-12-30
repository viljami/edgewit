//! The routes of what indices are made with: mappings of single fields, component and legacy templates, ingest
//! pipelines and synonyms sets; and stored scripts and search pipelines.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    component_templates, documented, ingest, legacy_templates, mappings, scripts, search_pipelines,
    state::AppState, synonyms,
};

/// `_mapping/field`, `_component_template`, `_template`, `_ingest`, `_search/pipeline`, `_scripts` and `_synonyms`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    of_scripts(router)
        .routes(documented(&[Method::GET], routes!(mappings::field::get)))
        .routes(documented(
            &[Method::GET],
            routes!(mappings::field::get_all),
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
            routes!(
                search_pipelines::put,
                search_pipelines::get,
                search_pipelines::delete
            ),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(search_pipelines::get_all),
        ))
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

fn of_scripts(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::PUT, Method::POST, Method::GET, Method::DELETE],
            routes!(scripts::put, scripts::post, scripts::get, scripts::delete),
        ))
        .routes(documented(
            &[Method::PUT, Method::POST],
            routes!(scripts::put_for, scripts::post_for),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(scripts::painless::context),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(scripts::painless::execute, scripts::painless::post_execute),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(scripts::languages::languages),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(scripts::languages::contexts),
        ))
}
