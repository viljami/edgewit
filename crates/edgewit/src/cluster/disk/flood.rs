//! The flood stage block (ADR 0056), as OpenSearch's disk threshold monitor: an index with a copy on a disk past
//! the flood stage watermark gets `index.blocks.read_only_allow_delete`, and loses it once every node holding a copy
//! is below the high watermark again.

use std::{collections::BTreeSet, sync::Arc};

use axum::{
    body::Body,
    http::{Method, Request, header},
};
use edgewit_cluster::{ClusterState, state::disk::Level};

use super::super::route::{self, Context};

/// The version that refuses writes to a blocked index: before every member runs it, nothing is blocked.
pub const SINCE: (u64, u64) = (3, 17);

/// The names of the indices to block and of those to release, given the uuids of those `blocked` now.
#[must_use]
pub fn changes(state: &ClusterState, blocked: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let data = state
        .live_members()
        .filter(|member| member.is_data())
        .count();
    let levels = state.metadata.disk.levels(&state.disk, data);
    let mut block = Vec::new();
    let mut release = Vec::new();
    for (uuid, index) in &state.metadata.indices {
        let nodes: BTreeSet<&String> = state
            .allocation
            .get(uuid)
            .into_iter()
            .flatten()
            .flat_map(|copies| copies.primary.iter().chain(&copies.replicas))
            .collect();
        let level = |node: &&String| levels.get(*node).copied();
        let flooded = nodes
            .iter()
            .any(|node| level(node) == Some(Level::FloodStage));
        // A node without a measure might be full: the block stays, as OpenSearch keeps it.
        let clear = nodes
            .iter()
            .all(|node| level(node).is_some_and(|level| level < Level::High));
        let is_blocked = blocked.contains(uuid);
        if flooded && !is_blocked {
            block.push(index.name.clone());
        } else if is_blocked && clear && !levels.is_empty() {
            release.push(index.name.clone());
        }
    }
    (block, release)
}

/// The uuids of the indices that have the block on this node.
#[must_use]
pub fn blocked(context: &Arc<Context>) -> BTreeSet<String> {
    context
        .engine
        .catalog()
        .list()
        .into_iter()
        .filter(|meta| meta.settings.read_only_allow_delete)
        .map(|meta| meta.uuid)
        .collect()
}

/// Sets or removes the block on `names` as `PUT /{index}/_settings` does, through the manager's metadata path.
pub async fn apply(context: &Arc<Context>, names: &[String], on: bool) {
    let value = if on { "true" } else { "null" };
    let body = format!(r#"{{"index.blocks.read_only_allow_delete": {value}}}"#);
    for name in names {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = Method::PUT;
        *request.uri_mut() = format!("/{name}/_settings").parse().unwrap_or_default();
        request.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json"),
        );
        let response = route::metadata_now(context, request).await;
        if response.status().is_success() {
            let what = if on { "blocked writes to" } else { "released" };
            tracing::warn!("flood stage watermark: {what} index [{name}]");
        } else {
            tracing::warn!(
                "flood stage watermark: cannot change the block of [{name}]: {}",
                response.status()
            );
        }
    }
}

/// Blocks and releases the indices `state` calls for.
pub async fn enforce(context: &Arc<Context>) {
    let state = context.cluster.state();
    let (block, release) = changes(&state, &blocked(context));
    apply(context, &block, true).await;
    apply(context, &release, false).await;
}

#[cfg(test)]
mod tests;
