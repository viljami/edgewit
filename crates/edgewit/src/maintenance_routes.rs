//! The routes that keep indices in shape.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    cluster_settings, documented, index_blocks, knn_cache, maintenance, open_close, resize, scale,
    search_analyzers, segments, settings, shard_stores, state::AppState, tiers, upgrade,
};

/// `_flush`, `_flush/synced`, `_forcemerge`, `_cache/clear`, `_close`, `_open`, `_block`, `_scale`, `_tier`, `_clone`, `_split`, `_shrink` and
/// `_plugins/_knn/`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    crate::insights::routes(crate::workload::routes(router))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::synced_flush_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::synced_flush),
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
        .routes(documented(
            &[Method::POST],
            routes!(search_analyzers::refresh),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(search_analyzers::nameless),
        ))
        .routes(documented(&[Method::GET], routes!(knn_cache::warm_up)))
        .routes(documented(&[Method::POST], routes!(knn_cache::clear_cache)))
        .routes(documented(&[Method::POST], routes!(tiers::warm)))
        .routes(documented(&[Method::POST], routes!(tiers::hot)))
        .routes(documented(&[Method::POST], routes!(tiers::cancel)))
        .routes(documented(&[Method::GET], routes!(tiers::status)))
        .routes(documented(&[Method::GET], routes!(crate::cat::tiers::all)))
        .routes(documented(&[Method::GET], routes!(segments::all)))
        .routes(documented(&[Method::GET], routes!(segments::some)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(upgrade::status_of_all, upgrade::upgrade_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(upgrade::status_of_some, upgrade::upgrade_some),
        ))
        .routes(documented(&[Method::GET], routes!(shard_stores::all)))
        .routes(documented(&[Method::GET], routes!(shard_stores::some)))
        .routes(documented(
            &[Method::GET],
            routes!(settings::get_named_singular),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cluster_settings::describe::describe),
        ))
        .routes(documented(&[Method::POST], routes!(open_close::close)))
        .routes(documented(&[Method::POST], routes!(open_close::open)))
        .routes(documented(&[Method::POST], routes!(open_close::close_none)))
        .routes(documented(&[Method::POST], routes!(open_close::open_none)))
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
}
