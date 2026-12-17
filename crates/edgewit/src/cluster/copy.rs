//! The coordinating side of `_reindex` and of a new snapshot in a cluster (ADR 0025): both need a step before or
//! after the per-node work that one node must do alone.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};

use super::route::{Context, broadcast, forward, metadata, run_here};

/// `_reindex`: the destination is created first when it is missing, as a metadata change on the manager, so every
/// node writes into the same index; then the copy runs on every data node, each copying its own primaries.
pub(super) async fn reindex(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some((dest, mappings)) = crate::reindex::missing_dest(&context.engine, &body)
        && let Ok(uri) = format!("/{dest}").parse::<Uri>()
    {
        let mut create = Request::new(Body::from(mappings));
        *create.method_mut() = Method::PUT;
        *create.uri_mut() = uri;
        *create.headers_mut() = parts.headers.clone();
        // A refused name is reported by the copy itself, item by item, as OpenSearch reports it.
        drop(metadata(context, create).await);
    }
    broadcast(context, Request::from_parts(parts, Body::from(body))).await
}

/// A new snapshot in a shared `fs` repository: every live data node writes its own primaries into it, then this node
/// writes the description, which counts a shard whose node did not answer as failed.
pub(super) async fn snapshot(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let part = |name: &'static str| {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        request
            .headers_mut()
            .insert(crate::snapshots::PART, HeaderValue::from_static(name));
        request
    };
    let state = context.cluster.state();
    let writers = state
        .live_members()
        .filter(|member| member.is_data())
        .cloned();
    let answers = futures_util::future::join_all(writers.map(|member| {
        let request = part("shards");
        async move {
            if member.id == context.cluster.local.id {
                run_here(context, request).await
            } else {
                forward(context, &member, request).await
            }
        }
    }))
    .await;
    if let Some(refused) = answers
        .into_iter()
        .find(|answer| answer.status().is_client_error())
    {
        return refused;
    }
    run_here(context, part("info")).await
}
