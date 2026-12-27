//! The routes of the `_cat` APIs.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{cat, documented, state::AppState};

/// Adds every `_cat` route to `router`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    segments(paged(router))
        .routes(documented(&[Method::GET], routes!(cat::list::list)))
        .routes(documented(&[Method::GET], routes!(cat::tasks::tasks)))
        .routes(documented(&[Method::GET], routes!(cat::all)))
        .routes(documented(&[Method::GET], routes!(cat::some)))
        .routes(documented(&[Method::GET], routes!(cat::cluster::health)))
        .routes(documented(&[Method::GET], routes!(cat::cluster::nodes)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::cluster::shards_all),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::cluster::shards_some),
        ))
        .routes(documented(&[Method::GET], routes!(cat::count::count_all)))
        .routes(documented(&[Method::GET], routes!(cat::count::count_some)))
        .routes(documented(&[Method::GET], routes!(cat::count::aliases_all)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::count::aliases_some),
        ))
        .routes(documented(&[Method::GET], routes!(cat::templates::all)))
        .routes(documented(&[Method::GET], routes!(cat::plugins::plugins)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::segment_replication::all),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::segment_replication::some),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::attributes::nodeattrs),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::attributes::fielddata),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::attributes::fielddata_of),
        ))
        .routes(documented(&[Method::GET], routes!(cat::node_info::master)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::cluster_manager),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::pending_tasks),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::thread_pool),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::thread_pool_of),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::allocation::allocation),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::allocation::allocation_of),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::repositories),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::snapshots),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::node_info::snapshots_of_none),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::recovery::recovery_all),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::recovery::recovery_some),
        ))
        .routes(documented(&[Method::GET], routes!(cat::templates::some)))
}

/// The segments of indices and of points in time.
fn segments(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET],
            routes!(cat::segments::segments_all),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::segments::segments_some),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::pit_segments::of_some),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(cat::pit_segments::of_all),
        ))
}

/// `_list`, the tables in pages.
fn paged(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(cat::paged::list)))
        .routes(documented(&[Method::GET], routes!(cat::paged::indices)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::paged::indices_some),
        ))
        .routes(documented(&[Method::GET], routes!(cat::paged::shards)))
        .routes(documented(&[Method::GET], routes!(cat::paged::shards_some)))
        .routes(documented(&[Method::GET], routes!(cat::workload::all)))
        .routes(documented(&[Method::GET], routes!(cat::workload::of_group)))
        .routes(documented(&[Method::GET], routes!(cat::workload::on_node)))
        .routes(documented(
            &[Method::GET],
            routes!(cat::workload::of_group_on_node),
        ))
}
