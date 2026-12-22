//! The stored security files in a cluster (ADR 0099): users, roles and role mappings, the audit configuration and the
//! API keys are the same on every node. The node that takes a change through the REST API sends the new file to the
//! cluster manager, which writes it under its metadata lock and publishes it with the cluster's metadata; every node
//! then writes it and puts it in force ([`super::sync`]).

use std::{io, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};

use super::{route::Context, sync};
use crate::security::store;

/// The manager's transport endpoint that takes a file.
pub const PATH: &str = "/_cluster_internal/security_file";

/// How long the manager may take to write, publish and see every node apply the file.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Takes a file, `[name, text]` with a name under `_security/`, as the manager.
pub async fn endpoint(
    State(context): State<Arc<Context>>,
    Json((file, text)): Json<(String, String)>,
) -> Response {
    match put(&context, &file, &text).await {
        Ok(()) => Json(()).into_response(),
        Err(reason) => (StatusCode::SERVICE_UNAVAILABLE, reason).into_response(),
    }
}

/// Has the manager write and publish the security file `file` (a name in `<data_dir>/_security`): this node when it
/// is the manager. Returns once every node has it.
///
/// # Errors
///
/// The file is not text, there is no manager, or it did not take the file.
pub async fn send(context: &Context, file: &str, bytes: Vec<u8>) -> io::Result<()> {
    let text = String::from_utf8(bytes).map_err(io::Error::other)?;
    let file = format!("{}/{file}", store::DIR);
    if context.cluster.is_leader() {
        return put(context, &file, &text).await.map_err(io::Error::other);
    }
    let manager = context
        .cluster
        .manager()
        .ok_or_else(|| io::Error::other("no cluster manager is elected"))?;
    context
        .cluster
        .client
        .post_json::<_, ()>(&manager.transport, PATH, &(file, text), TIMEOUT)
        .await
        .map_err(|err| io::Error::other(err.to_string()))
}

/// Writes `file` and publishes it, as the manager.
async fn put(context: &Context, file: &str, text: &str) -> Result<(), String> {
    if !store::SHARED.contains(&file) {
        return Err(format!("[{file}] is not a security file"));
    }
    if !context.cluster.is_leader() {
        return Err("this node is no longer the cluster manager".to_owned());
    }
    let _guard = context.cluster.lock_metadata().await;
    let (dir, name) = file.split_once('/').unwrap_or((store::DIR, file));
    store::write_private(&context.node.data_dir.join(dir), name, text.as_bytes())
        .map_err(|err| err.to_string())?;
    let version = sync::publish(&context.cluster, &context.engine, &context.node).await?;
    // The other nodes put it in force as they write it; this one wrote it already.
    if let Some(layer) = context.cluster.security.get() {
        layer.reload();
    }
    // A client's next request to any node sees the change.
    if !context.cluster.wait_applied_everywhere(version).await {
        tracing::warn!("a node has not applied cluster state {version} yet");
    }
    Ok(())
}
