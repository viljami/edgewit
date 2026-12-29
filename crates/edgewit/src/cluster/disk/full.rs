//! The block on new indices while no disk has room (ADR 0471), as OpenSearch's disk threshold monitor: once every data
//! node is past the high watermark, `cluster.blocks.create_index` is set, and once one is below it again, it goes.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Method, Request, header},
};
use edgewit_cluster::{ClusterState, state::disk::Level};

use super::super::route::{self, Context};
use crate::guards::CREATE_INDEX;

/// Whether the block goes by itself.
pub const AUTO_RELEASE: &str = "cluster.blocks.create_index.auto_release";

/// The version that has the block: an older node would not know the setting.
pub const SINCE: (u64, u64) = (28, 0);

/// What to make of the block, which `is_set` or not: `None` leaves it as it is. A block that somebody set by hand is
/// released too, as OpenSearch does.
#[must_use]
pub fn change(state: &ClusterState, is_set: bool, is_released: bool) -> Option<bool> {
    let data = state
        .live_members()
        .filter(|member| member.is_data())
        .count();
    let levels = state.metadata.disk.levels(&state.disk, data);
    if levels.is_empty() {
        return None;
    }
    let is_full = levels.values().all(|level| *level >= Level::High);
    match (is_full, is_set) {
        (true, false) => Some(true),
        (false, true) if is_released => Some(false),
        _ => None,
    }
}

/// Sets or releases the block when `state` calls for it, as `PUT /_cluster/settings` does.
pub async fn enforce(context: &Arc<Context>) {
    let settings = &context.node.settings;
    let is_released = settings.is_on(AUTO_RELEASE);
    let state = context.cluster.state();
    let Some(on) = change(&state, settings.is_on(CREATE_INDEX), is_released) else {
        return;
    };
    let value = if on { "true" } else { "null" };
    let mut request = Request::new(Body::from(format!(
        r#"{{"persistent": {{"{CREATE_INDEX}": {value}}}}}"#
    )));
    *request.method_mut() = Method::PUT;
    *request.uri_mut() = "/_cluster/settings".parse().unwrap_or_default();
    request.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    let status = route::metadata_now(context, request).await.status();
    if !status.is_success() {
        tracing::warn!("high disk watermark: cannot change {CREATE_INDEX}: {status}");
    } else if on {
        tracing::warn!("high disk watermark: every data node is past it, so no index can be made");
    } else {
        tracing::warn!(
            "high disk watermark: a data node is below it again, so indices can be made"
        );
    }
}

#[cfg(test)]
mod tests;
