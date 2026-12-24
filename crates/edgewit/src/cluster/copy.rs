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
use crate::security::{Caller, restrictions::Reader};

/// `_reindex`: the destination is created first when it is missing, as a metadata change on the manager, so every
/// node writes into the same index; then the copy runs on every data node, each copying its own primaries. A
/// copy from another cluster (ADR 0136) runs on this node alone.
pub(super) async fn reindex(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // One node reads another cluster, and writes through this one's `_bulk`.
    if serde_json::from_slice(&body).is_ok_and(|body| crate::reindex::is_remote(&body)) {
        return run_here(context, Request::from_parts(parts, Body::from(body))).await;
    }
    let reader = Reader::new(parts.extensions.get::<Caller>());
    if let Some((dest, mappings)) = crate::reindex::missing_dest(&context.engine, &reader, &body)
        && let Ok(uri) = super::bulk::creation_path(&context.engine, &dest).parse::<Uri>()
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

/// A new snapshot in a shared `fs` repository (ADR 0066): this node writes its description marked in progress, every
/// live data node writes its own primaries into it, then this node finishes it, counting a shard whose node did not
/// answer as failed. Without `wait_for_completion` the answer comes once the snapshot is started.
pub(super) async fn snapshot(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // The last `wait_for_completion` counts; the node that starts the snapshot refuses a bad value first.
    let wait = parts
        .uri
        .query()
        .unwrap_or_default()
        .split('&')
        .filter_map(|pair| match pair.split_once('=') {
            Some(("wait_for_completion", value)) => Some(value),
            None if pair == "wait_for_completion" => Some(""),
            _ => None,
        })
        .next_back()
        .is_some_and(|value| matches!(value, "" | "true"));
    let part = move |name: &'static str| {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        request
            .headers_mut()
            .insert(crate::snapshot_create::PART, HeaderValue::from_static(name));
        request
    };
    let started = run_here(context, part("start")).await;
    if !started.status().is_success() {
        return started;
    }
    if !wait {
        let context = Arc::clone(context);
        tokio::spawn(async move { drop(take(&context, &part).await) });
        return started;
    }
    take(context, &part).await
}

/// The steps of a started snapshot: the primaries on every live data node, then the finish here.
async fn take(context: &Arc<Context>, part: &impl Fn(&'static str) -> Request) -> Response {
    let state = context.cluster.state();
    let writers = state
        .live_members()
        .filter(|member| member.is_data())
        .cloned();
    futures_util::future::join_all(writers.map(|member| {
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
    run_here(context, part("info")).await
}
