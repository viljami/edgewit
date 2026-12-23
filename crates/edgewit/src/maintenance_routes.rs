//! The routes that keep indices in shape, and those of component templates, ingest pipelines and synonyms sets.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    component_templates, documented, index_blocks, ingest, maintenance, open_close, resize, scale,
    state::AppState, synonyms,
};

/// `_flush`, `_forcemerge`, `_cache/clear`, `_close`, `_open`, `_block`, `_clone`, `_split`, `_shrink`, component templates, ingest pipelines and synonyms
/// sets.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::force_merge_all),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::force_merge),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::clear_cache_all),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::clear_cache),
        ))
        .routes(documented(&[Method::POST], routes!(open_close::close)))
        .routes(documented(&[Method::POST], routes!(open_close::open)))
        .routes(documented(&[Method::PUT], routes!(index_blocks::put)))
        .routes(documented(&[Method::POST], routes!(scale::post)))
        .routes(documented(
            &[Method::POST, Method::PUT],
            routes!(resize::clone),
        ))
        .routes(documented(
            &[Method::POST, Method::PUT],
            routes!(resize::split),
        ))
        .routes(documented(
            &[Method::POST, Method::PUT],
            routes!(resize::shrink),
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
