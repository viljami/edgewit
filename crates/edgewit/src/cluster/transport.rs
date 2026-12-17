//! The transport (ADR 0022): what a node serves to the other nodes on `transport.port`. Raft messages, discovery
//! probes and joins, requests another node forwards for this one to run, and the shard phase of searches. With auth
//! enabled every transport request needs the cluster's token, as the HTTP API does.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{any, post},
};

use super::{Cluster, discovery::Join, route::Context};

/// The transport's routes over `context`.
pub fn router(context: Arc<Context>) -> Router {
    Router::new()
        .route("/_raft/{kind}", post(raft))
        .route("/_cluster_internal/hello", post(hello))
        .route("/_cluster_internal/join", post(join))
        .route(super::APPLIED, post(applied))
        .route(
            "/_cluster_internal/search",
            post(super::search::shard_phase),
        )
        .route(super::shards::PATH, post(super::shards::endpoint))
        .route(
            super::replication::REPLICATE,
            post(super::replication::replicate),
        )
        .route(
            super::replication::RECOVER,
            post(super::replication::recover),
        )
        .route(
            super::replication::REFRESH,
            post(super::replication::refresh),
        )
        .route(
            super::replication::PROPOSE,
            post(super::replication::propose),
        )
        .route("/_cluster_internal/forward/{*path}", any(forward))
        .with_state(context)
        // A whole shard copy and a big shard phase answer are larger than axum's default body limit.
        .layer(axum::extract::DefaultBodyLimit::disable())
}

async fn raft(
    State(context): State<Arc<Context>>,
    Path(kind): Path<String>,
    body: Bytes,
) -> Response {
    match edgewit_cluster::rpc::handle(&context.cluster.raft, &kind, &body).await {
        Ok(answer) => (
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            answer,
        )
            .into_response(),
        Err(reason) => (StatusCode::BAD_REQUEST, reason).into_response(),
    }
}

async fn hello(State(context): State<Arc<Context>>) -> Response {
    Json(context.cluster.hello()).into_response()
}

async fn join(State(context): State<Arc<Context>>, Json(request): Json<Join>) -> Response {
    let cluster: &Cluster = &context.cluster;
    if request.cluster_name != cluster.name {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "node [{}] is in cluster [{}], not [{}]",
                request.member.name, request.cluster_name, cluster.name
            ),
        )
            .into_response();
    }
    if !cluster.is_leader() {
        return (StatusCode::CONFLICT, "not the cluster manager").into_response();
    }
    match cluster.admit(request.member).await {
        Ok(()) => Json(()).into_response(),
        Err(reason) => (StatusCode::SERVICE_UNAVAILABLE, reason).into_response(),
    }
}

/// Answers once this node has applied the state version the body names.
async fn applied(State(context): State<Arc<Context>>, Json(version): Json<u64>) -> Response {
    if context.cluster.wait_synced(version).await {
        Json(()).into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "behind the cluster state").into_response()
    }
}

/// A request another node sends for this node to run: `/{*path}` is its path.
async fn forward(State(context): State<Arc<Context>>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    let original = parts
        .uri
        .path_and_query()
        .map_or("", |path| path.as_str())
        .strip_prefix(super::route::FORWARD)
        .unwrap_or("/");
    // The transport route's own path parameters must not reach the API's handlers.
    parts.extensions = axum::http::Extensions::new();
    match original.parse() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    super::route::forwarded(&context, Request::from_parts(parts, body)).await
}
