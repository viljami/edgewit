//! Requests the elected cluster manager carries out (ADR 0111). While none is elected, or the one this node knows is
//! gone or no longer the manager, a request waits here, before it holds a lock or changed anything, and is sent again
//! once there is a manager.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::ClusterState;
use edgewit_core::engine::Engine;
use edgewit_notifications::Refusal;
use tokio::time::Instant;

use super::{Context, FORWARD_TIMEOUT, Kind, STATE_VERSION, classify, run_here, send, unavailable};
use crate::{
    cluster::{Cluster, sync, tasks::NOT_THE_MANAGER},
    error::OpenSearchError,
    manager_timeout::ManagerTimeout,
    node::Node,
    state::AppState,
};

/// How often a waiting request looks for a cluster manager.
const LOOK: Duration = Duration::from_millis(50);

/// Carries out `request`, a metadata change or a read of the manager's memory: here when this node is the manager,
/// else on the manager. The answer waits until this node holds the state a change made, so the client's next request
/// here sees it.
pub(in crate::cluster) async fn metadata(context: &Arc<Context>, request: Request) -> Response {
    let ManagerTimeout(wait) = request.extensions().get().copied().unwrap_or_default();
    let started = Instant::now();
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    loop {
        let request = Request::from_parts(parts.clone(), Body::from(body.clone()));
        if let Some(response) = attempt(context, request).await {
            return response;
        }
        let left = wait.saturating_sub(started.elapsed());
        if left.is_zero() {
            return OpenSearchError::no_cluster_manager().into_response();
        }
        tokio::time::sleep(LOOK.min(left)).await;
    }
}

/// [`metadata`] for the node's own work, which comes back to it later: without a manager it fails at once.
pub(in crate::cluster) async fn metadata_now(
    context: &Arc<Context>,
    mut request: Request,
) -> Response {
    request
        .extensions_mut()
        .insert(ManagerTimeout(Duration::ZERO));
    metadata(context, request).await
}

/// The manager's answer, or `None` when no manager took the request.
async fn attempt(context: &Arc<Context>, request: Request) -> Option<Response> {
    if context.cluster.is_leader() {
        if !context.cluster.caught_up() {
            return None;
        }
        return unless_refused(as_manager(context, request).await).await;
    }
    let manager = context.cluster.manager()?;
    let response = match send(context, &manager, request, FORWARD_TIMEOUT).await {
        Ok(response) => response,
        Err(failed) if failed.unreachable => return None,
        Err(failed) => return Some(failed.response),
    };
    let response = unless_refused(response).await?;
    if let Some(version) = super::state_version(response.headers())
        && !context.cluster.wait_synced(version).await
    {
        return Some(unavailable(
            "the change was made but has not reached this node yet",
        ));
    }
    Some(response)
}

/// `response`, unless it says that the node asked is not the manager, or lost its election before it could make the
/// change: nothing was changed.
async fn unless_refused(response: Response) -> Option<Response> {
    if response.status() != StatusCode::SERVICE_UNAVAILABLE {
        return Some(response);
    }
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap_or_default();
    let refused = serde_json::from_slice::<serde_json::Value>(&body)
        .is_ok_and(|body| body["error"]["reason"] == NOT_THE_MANAGER);
    (!refused).then(|| Response::from_parts(parts, Body::from(body)))
}

/// Carries out a request another node forwarded to this one as the manager.
pub(super) async fn forwarded(context: &Context, request: Request) -> Response {
    if !context.cluster.is_leader() {
        return unavailable(NOT_THE_MANAGER);
    }
    as_manager(context, request).await
}

/// Carries out `request` as the manager.
async fn as_manager(context: &Context, request: Request) -> Response {
    let (method, path) = (request.method().clone(), request.uri().path().to_owned());
    if !matches!(classify(&method, &path), Kind::Metadata | Kind::Scale) {
        return run_here(context, request).await;
    }
    let (cluster, engine, node) = (&context.cluster, &context.engine, &context.node);
    let change = run_here(context, request);
    changing(cluster, engine, node, (&method, &path), change).await
}

/// Makes a metadata change on the cluster manager, this node: `change` runs as one task of its queue, for the request
/// `method path`, on its own catalog, which is then published.
pub(crate) async fn changing(
    cluster: &Cluster,
    engine: &Engine,
    node: &Node,
    (method, path): (&Method, &str),
    change: impl Future<Output = Response>,
) -> Response {
    let (priority, source) = crate::cluster::tasks::of_request(method.as_str(), path);
    let ticket = cluster.tasks.track(priority, source);
    let _guard = cluster.lock_metadata().await;
    ticket.start();
    let before = match sync::before_first_change(cluster, engine, node) {
        Ok(before) => before,
        Err(err) => return unavailable(&format!("cannot read the cluster metadata: {err}")),
    };
    let published = async { publish(cluster, engine, node, change.await, before).await };
    crate::cluster::tasks::as_task(published).await
}

/// Makes the `change`, for a request to `path` that does not hold the metadata lock or for none. In a cluster it is made
/// as [`changing`] makes it, and published.
///
/// # Errors
///
/// Those of `change`, or this node is no longer the cluster manager.
pub(crate) async fn changing_state<T>(
    state: &AppState,
    path: &str,
    change: impl Future<Output = Result<T, OpenSearchError>>,
) -> Result<T, OpenSearchError> {
    let Some(cluster) = &state.cluster else {
        return change.await;
    };
    let mut made = None;
    let change = async {
        let done = change.await;
        let status = done
            .as_ref()
            .err()
            .map_or(StatusCode::OK, OpenSearchError::status);
        made = Some(done);
        status.into_response()
    };
    let request = (&Method::POST, path);
    let published = changing(cluster, &state.engine, &state.node, request, change).await;
    match made {
        Some(Ok(_)) if !published.status().is_success() => {}
        Some(done) => return done,
        None => {}
    }
    Err(Refusal {
        status: 503,
        kind: "status_exception",
        reason: "the cluster did not take the change".into(),
    }
    .into())
}

/// Publishes the change that `response` says was made, or puts the metadata back to `before` when it is the cluster's
/// first and is not committed.
async fn publish(
    cluster: &Cluster,
    engine: &Engine,
    node: &Node,
    mut response: Response,
    before: Option<ClusterState>,
) -> Response {
    if !response.status().is_success() {
        return response;
    }
    let published = sync::publish(cluster, engine, node).await;
    // Else the request, sent again, would find what it made the first time.
    if published.is_err()
        && let Some(before) = before
        && cluster.state().metadata.files.is_empty()
    {
        sync::restore(cluster, engine, node, &before);
    }
    match published {
        Ok(version) => {
            // Every node then knows the change: a client's next request to any node sees it.
            if !cluster.wait_applied_everywhere(version).await {
                tracing::warn!("a node has not applied cluster state {version} yet");
            }
            if let Ok(value) = HeaderValue::from_str(&version.to_string()) {
                response.headers_mut().insert(STATE_VERSION, value);
            }
            response
        }
        Err(reason) if reason == NOT_THE_MANAGER => unavailable(NOT_THE_MANAGER),
        Err(reason) => unavailable(&format!("the cluster did not accept the change: {reason}")),
    }
}

#[cfg(test)]
mod tests;
