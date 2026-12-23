//! `POST /{index}/_scale` in a cluster (ADR 0144), led by the node that was asked. To leave an index only the copies
//! that search, the cluster manager refuses its writes, each node uploads all that its primaries hold, and the manager
//! then takes the primaries and replicas away. When a step fails the index takes writes again.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    extract::State,
    http::{HeaderName, HeaderValue, Request, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};

use super::{
    route::{Context, metadata, unavailable},
    search_copies,
};
use crate::scale::{STEP, Step, search_only};

/// The transport path on which a node uploads what its primaries of an index hold.
pub const UPLOAD: &str = "/_cluster_internal/scale/upload";

/// How long a node may take to upload.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Handles the request of a client.
pub(super) async fn run(context: &Arc<Context>, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let prepared = step(context, &parts, &body, Step::Prepare).await;
    if !prepared.status().is_success() || search_only(&body).is_ok_and(|only| !only) {
        return prepared;
    }
    let name = parts.uri.path().trim_start_matches('/');
    let name = name.split('/').next().unwrap_or_default();
    let done = match upload_all(context, &super::route::percent_decode(name)).await {
        Ok(()) => step(context, &parts, &body, Step::Finish).await,
        Err(reason) => unavailable(&format!("the index was not scaled: {reason}")),
    };
    if !done.status().is_success() {
        let undone = step(context, &parts, &body, Step::Undo).await;
        if !undone.status().is_success() {
            tracing::warn!("[{name}] still refuses writes after a [_scale] that failed");
        }
    }
    done
}

/// Has the cluster manager take one step.
async fn step(context: &Arc<Context>, parts: &Parts, body: &Bytes, step: Step) -> Response {
    let mut request = Request::from_parts(parts.clone(), Body::from(body.clone()));
    request.headers_mut().insert(
        HeaderName::from_static(STEP),
        HeaderValue::from_static(step.name()),
    );
    metadata(context, request).await
}

/// Has every node with a primary of index `name` upload what it holds.
async fn upload_all(context: &Context, name: &str) -> Result<(), String> {
    let meta = context.engine.catalog().get(name);
    let meta = meta.ok_or_else(|| format!("no such index [{name}]"))?;
    let cluster = &context.cluster;
    let state = cluster.state();
    let mut nodes = BTreeSet::new();
    for shard in 0..meta.settings.number_of_shards {
        let primary = state
            .copies(&meta.uuid, shard)
            .and_then(|copies| copies.primary.clone())
            .filter(|node| state.live.contains(node))
            .ok_or_else(|| format!("primary shard [{shard}] is not active"))?;
        nodes.insert(primary);
    }
    let uploads = nodes
        .iter()
        .filter_map(|node| state.members.get(node))
        .map(|member| {
            let upload =
                cluster
                    .client
                    .post_json::<_, ()>(&member.transport, UPLOAD, &meta.uuid, TIMEOUT);
            cluster.unless_gone(&member.id, upload)
        });
    let uploads = futures_util::future::join_all(uploads).await;
    let mut uploads = uploads.into_iter();
    uploads.try_for_each(|uploaded| uploaded.map_err(|err| err.message))
}

/// The transport endpoint: uploads what this node's primaries of index `uuid` hold, and tells the copies that search.
pub async fn upload(State(context): State<Arc<Context>>, Json(uuid): Json<String>) -> Response {
    let (cluster, engine) = (Arc::clone(&context.cluster), Arc::clone(&context.engine));
    let uploaded = tokio::task::spawn_blocking(move || {
        engine.back_up_all(&uuid)?;
        let held = cluster.state().shards_of(&cluster.local.id);
        for (_, shard) in held.into_iter().filter(|(of, _)| *of == uuid) {
            search_copies::uploaded(&cluster, &uuid, shard);
        }
        Ok::<_, edgewit_core::error::IndexError>(())
    })
    .await;
    match uploaded {
        Ok(Ok(())) => Json(()).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
