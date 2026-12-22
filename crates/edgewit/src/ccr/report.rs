//! `GET /_plugins/_replication/follower_stats` and `leader_stats` (ADR 0090), as the replication plugin answers
//! them. The follower counts are the cluster manager's, which replays every follower; the leader counts are summed
//! over every node, each answering for the changes it served.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::error::IndexError;

use super::{
    stats::{self, Lead},
    store,
};
use crate::{
    cluster::{Cluster, route::Context},
    error::OpenSearchError,
    params, render,
    state::AppState,
};

/// The transport path of one node's leader counts.
pub const LEADER_STATS: &str = "/_cluster_internal/ccr/leader_stats";

/// How long a node may take to give its counts.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Handles `GET /_plugins/_replication/follower_stats`, on the cluster manager.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_replication/follower_stats",
    responses((status = 200, description = "The followers by state, then the syncing ones' counts, summed and in `index_stats`."))
)]
pub async fn follower_stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let followers = store::load(&state.node.data_dir)
        .map_err(|err| OpenSearchError::from(IndexError::from(err)))?;
    let counts = state
        .cluster
        .as_ref()
        .map(|cluster| cluster.replication.followers())
        .unwrap_or_default();
    let catalog = state.engine.catalog();
    let body = stats::follower_stats(&followers, &counts, |name| {
        catalog
            .get(name)
            .map_or(1, |meta| meta.settings.number_of_shards)
    });
    Ok(render::json(&body, pretty))
}

/// Handles `GET /_plugins/_replication/leader_stats`: every live node's counts, summed.
///
/// # Errors
///
/// 400 for a bad parameter; a node that does not answer is left out.
#[utoipa::path(
    get,
    path = "/_plugins/_replication/leader_stats",
    responses((status = 200, description = "`num_replicated_indices`, the leader indices' counts, summed and in `index_stats`."))
)]
pub async fn leader_stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let leaders = match &state.cluster {
        Some(cluster) => every_node(cluster).await,
        None => BTreeMap::new(),
    };
    Ok(render::json(&stats::leader_stats(&leaders), pretty))
}

/// The leader counts of every live node, summed.
async fn every_node(cluster: &Arc<Cluster>) -> BTreeMap<String, Lead> {
    let state = cluster.state();
    let answers = futures_util::future::join_all(state.live_members().map(|member| async move {
        if member.id == cluster.local.id {
            return Some(cluster.replication.leaders());
        }
        let reply = cluster
            .client
            .send(
                &member.transport,
                Method::POST,
                LEADER_STATS,
                &HeaderMap::new(),
                Bytes::new(),
                TIMEOUT,
            )
            .await
            .ok()?;
        postcard::from_bytes(&reply.body).ok()
    }))
    .await;
    let mut all = BTreeMap::new();
    for answer in answers.into_iter().flatten() {
        stats::merge(&mut all, answer);
    }
    all
}

/// The transport endpoint of [`LEADER_STATS`]: this node's leader counts, in `postcard`.
pub async fn node_leader_stats(State(context): State<Arc<Context>>) -> Response {
    match postcard::to_allocvec(&context.cluster.replication.leaders()) {
        Ok(bytes) => bytes.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
