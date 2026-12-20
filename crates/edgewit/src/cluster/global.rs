//! A restore's global state in a cluster (ADR 0067): the node that restores sends the snapshot's global state files
//! to the cluster manager, which writes them under its metadata lock and publishes them like any metadata change.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};

use super::{route::Context, sync};

/// The manager's transport endpoint that takes the files.
pub const PATH: &str = "/_cluster_internal/global_state";

/// How long the manager may take to write, publish and see every node apply the files.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Takes the files as the manager.
pub async fn endpoint(
    State(context): State<Arc<Context>>,
    Json(files): Json<Vec<(String, String)>>,
) -> Response {
    match put(&context, &files).await {
        Ok(()) => Json(()).into_response(),
        Err(reason) => (StatusCode::SERVICE_UNAVAILABLE, reason).into_response(),
    }
}

/// Has the manager write and publish `files`: this node when it is the manager.
///
/// # Errors
///
/// There is no manager, or it did not take the files.
pub async fn send(context: &Context, files: &[(String, String)]) -> Result<(), String> {
    if context.cluster.is_leader() {
        return put(context, files).await;
    }
    let manager = context
        .cluster
        .manager()
        .ok_or_else(|| "no cluster manager is elected".to_owned())?;
    context
        .cluster
        .client
        .post_json::<_, ()>(&manager.transport, PATH, &files, TIMEOUT)
        .await
        .map_err(|err| err.to_string())
}

/// Writes `files` and publishes them, as the manager.
async fn put(context: &Context, files: &[(String, String)]) -> Result<(), String> {
    if !context.cluster.is_leader() {
        return Err("this node is no longer the cluster manager".to_owned());
    }
    let _guard = context.cluster.lock_metadata().await;
    crate::global_state::apply(&context.engine, &context.node, files)
        .map_err(|err| err.to_string())?;
    let version = sync::publish(&context.cluster, &context.engine, &context.node).await?;
    // A client's next request to any node sees the restored state.
    if !context.cluster.wait_applied_everywhere(version).await {
        tracing::warn!("a node has not applied cluster state {version} yet");
    }
    Ok(())
}
