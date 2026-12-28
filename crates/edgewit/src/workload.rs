//! Workload management (ADRs 0410 and 0411): searches in groups that share the node, each up to its limits. What a group is, is in
//! `edgewit-workload`; here are the API ([`api`], [`rules`], [`stats`]), the file and the numbers of the node ([`state`]), who gets
//! in ([`admission`]) and what the searches cost while they run ([`jobs`]). [`pressure`] stops searches on a node that is short
//! of something, and [`busy`] refuses new work.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/workload-management/wlm-feature-overview/>

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, state::AppState};

pub(crate) mod admission;
pub mod api;
pub(crate) mod between;
pub mod busy;
pub(crate) mod jobs;
mod permit;
pub mod pressure;
pub mod rules;
pub mod settings;
pub mod state;
pub mod stats;
pub(crate) mod tally;

/// `_wlm` and `_rules`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::PUT, Method::POST],
            routes!(api::list, api::put_new, api::post_new),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::POST, Method::DELETE],
            routes!(api::get, api::put, api::post, api::delete),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(rules::list, rules::put_new),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(rules::get, rules::put, rules::delete),
        ))
        .routes(documented(&[Method::GET], routes!(stats::all)))
        .routes(documented(&[Method::GET], routes!(stats::of_group)))
        .routes(documented(&[Method::GET], routes!(stats::on_node)))
        .routes(documented(&[Method::GET], routes!(stats::of_group_on_node)))
}

#[cfg(test)]
mod tests;
