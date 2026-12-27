//! The routes of what is asked of each node, besides its information and statistics.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{certificates, hot_threads, reload, usage};
use crate::{documented, state::AppState};

pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(usage::all)))
        .routes(documented(&[Method::GET], routes!(usage::metric)))
        .routes(documented(&[Method::GET], routes!(usage::of_nodes)))
        .routes(documented(&[Method::GET], routes!(usage::of_nodes_metric)))
        .routes(documented(&[Method::GET], routes!(hot_threads::all)))
        .routes(documented(&[Method::GET], routes!(hot_threads::of_nodes)))
        .routes(documented(&[Method::GET], routes!(hot_threads::of_cluster)))
        .routes(documented(
            &[Method::GET],
            routes!(hot_threads::of_cluster_nodes),
        ))
        .routes(documented(&[Method::POST], routes!(reload::all)))
        .routes(documented(&[Method::POST], routes!(reload::of_nodes)))
        .routes(documented(&[Method::GET], routes!(certificates::all)))
        .routes(documented(&[Method::GET], routes!(certificates::of_nodes)))
}
