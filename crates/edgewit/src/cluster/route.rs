//! Coordinating requests in a cluster (ADR 0022). Every node answers the whole API, as every OpenSearch node does:
//! a request that changes metadata runs on the elected cluster manager, which publishes the result; a request on
//! one document runs on the node that holds the document's shard; `_bulk` splits by node; searches fan out
//! ([`super::search`]); `_refresh` and `_delete_by_query` run on every data node. Everything else, reads of the
//! metadata and of the cluster's health included, is answered from this node's copy of the cluster state.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{engine::Engine, error::IndexError};
use serde_json::Value;
use tower::ServiceExt;

use super::{Cluster, STATE_VERSION};
use crate::{error::OpenSearchError, node::Node};

/// The transport path a forwarded request is sent to, followed by its own path.
pub const FORWARD: &str = "/_cluster_internal/forward";

/// How long a forwarded request may take.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(120);

/// What a coordinating node works with.
pub struct Context {
    pub cluster: Arc<Cluster>,
    pub engine: Arc<Engine>,
    pub node: Arc<Node>,
    /// The API as this node runs it on its own shards, without coordination.
    pub inner: Router,
}

/// What kind of request a coordinating node is handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Answered from this node's state.
    Local,
    /// Changes metadata: runs on the cluster manager.
    Metadata,
    /// One document of `index` by `id` (still percent-encoded).
    Document {
        index: String,
        id: String,
    },
    /// A new document of `index` with an id the coordinating node generates.
    AutoId {
        index: String,
    },
    Bulk,
    Mget,
    Search,
    /// Runs on every data node: `_refresh`, `_delete_by_query`, `_update_by_query` and `_stats`.
    Broadcast,
    /// `_reindex`: creates a missing destination, then runs on every data node.
    Reindex,
    /// Runs on every node it selects.
    NodesStats,
}

/// What `method path` is.
#[must_use]
pub fn classify(method: &Method, path: &str) -> Kind {
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let write = matches!(*method, Method::PUT | Method::POST | Method::DELETE);
    match segments.as_slice() {
        ["_cluster", "settings"] if method == Method::PUT => Kind::Metadata,
        ["_cluster", "voting_config_exclusions"] if write => Kind::Metadata,
        ["_index_template", ..] | ["_aliases"] | ["_plugins", "_ism" | "_rollup", ..] if write => {
            Kind::Metadata
        }
        ["_bulk"] | [_, "_bulk"] => Kind::Bulk,
        ["_search" | "_count" | "_msearch"] | [_, "_search" | "_count" | "_msearch"] => {
            Kind::Search
        }
        ["_refresh" | "_stats"]
        | ["_stats", _]
        | [
            _,
            "_refresh" | "_delete_by_query" | "_update_by_query" | "_stats",
        ]
        | [_, "_stats", _] => Kind::Broadcast,
        ["_reindex"] if method == Method::POST => Kind::Reindex,
        ["_nodes", "stats", ..] | ["_nodes", _, "stats", ..] => Kind::NodesStats,
        ["_mget"] | [_, "_mget"] => Kind::Mget,
        [name] if !name.starts_with('_') && matches!(*method, Method::PUT | Method::DELETE) => {
            Kind::Metadata
        }
        [
            name,
            "_mapping" | "_mappings" | "_settings" | "_alias" | "_aliases" | "_rollover",
            ..,
        ] if !name.starts_with('_') && write => Kind::Metadata,
        [index, "_doc"] if method == Method::POST => Kind::AutoId {
            index: (*index).to_owned(),
        },
        [index, "_doc" | "_create" | "_update", id] if !index.starts_with('_') => Kind::Document {
            index: (*index).to_owned(),
            id: (*id).to_owned(),
        },
        _ => Kind::Local,
    }
}

/// The public API of a node in a cluster.
pub fn router(context: Arc<Context>) -> Router {
    Router::new().fallback(move |request: Request| {
        let context = Arc::clone(&context);
        async move { coordinate(&context, request).await }
    })
}

/// Handles a client's request.
async fn coordinate(context: &Arc<Context>, request: Request) -> Response {
    let kind = classify(request.method(), request.uri().path());
    // Reads of this node's own state (health, `_cat`, `GET /`) answer at once; anything routed by the cluster state
    // waits until this node holds the current one.
    if kind != Kind::Local && !context.cluster.wait_caught_up().await {
        return unavailable("this node has not caught up with the cluster state");
    }
    match kind {
        // A search fans out from its own handler, which sees the cluster ([`super::search`]).
        Kind::Local | Kind::Search => run_here(context, request).await,
        Kind::Metadata => metadata(context, request).await,
        Kind::Document { index, id } => {
            document(context, request, &index, &percent_decode(&id)).await
        }
        Kind::AutoId { index } => auto_id(context, request, &index).await,
        Kind::Bulk => super::bulk::run(context, request).await,
        Kind::Mget => super::mget::run(context, request).await,
        Kind::Broadcast => broadcast(context, request).await,
        Kind::Reindex => reindex(context, request).await,
        Kind::NodesStats => super::stats::nodes(context, request).await,
    }
}

/// Handles a request another node forwarded: metadata changes as the manager, anything else on this node's shards.
pub async fn forwarded(context: &Arc<Context>, request: Request) -> Response {
    if let Some(version) = request
        .headers()
        .get(STATE_VERSION)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        && !context.cluster.wait_synced(version).await
    {
        return unavailable("this node has not caught up with the cluster state");
    }
    if classify(request.method(), request.uri().path()) == Kind::Metadata {
        if !context.cluster.is_leader() {
            return unavailable("this node is no longer the cluster manager");
        }
        return as_manager(context, request).await;
    }
    run_here(context, request).await
}

/// Runs `request` on this node only.
pub async fn run_here(context: &Context, request: Request) -> Response {
    match context.inner.clone().oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

/// A metadata change: here when this node is the manager, else on the manager. The answer waits until this node
/// holds the new state, so the client's next request here sees the change.
async fn metadata(context: &Arc<Context>, request: Request) -> Response {
    if context.cluster.is_leader() {
        return as_manager(context, request).await;
    }
    let Some(manager) = context.cluster.manager() else {
        return no_manager();
    };
    let response = forward(context, &manager, request).await;
    if let Some(version) = state_version(response.headers())
        && !context.cluster.wait_synced(version).await
    {
        return unavailable("the change was made but has not reached this node yet");
    }
    response
}

/// Makes a metadata change as the manager: on its own catalog first, then published to the cluster.
async fn as_manager(context: &Context, request: Request) -> Response {
    let _guard = context.cluster.lock_metadata().await;
    let mut response = run_here(context, request).await;
    if !response.status().is_success() {
        return response;
    }
    match super::sync::publish(&context.cluster, &context.engine, &context.node).await {
        Ok(version) => {
            // Every node then knows the change: a client's next request to any node sees it.
            if !context.cluster.wait_applied_everywhere(version).await {
                tracing::warn!("a node has not applied cluster state {version} yet");
            }
            if let Ok(value) = HeaderValue::from_str(&version.to_string()) {
                response.headers_mut().insert(STATE_VERSION, value);
            }
            response
        }
        Err(reason) => unavailable(&format!("the cluster did not accept the change: {reason}")),
    }
}

/// A request on one document: on the node holding its shard.
async fn document(context: &Arc<Context>, request: Request, index: &str, id: &str) -> Response {
    let catalog = context.engine.catalog();
    let name = percent_decode(index);
    let meta = catalog
        .write_index(&name)
        .or_else(|_| catalog.single_index(&name))
        .ok()
        .and_then(|name| catalog.get(&name));
    let Some(meta) = meta else {
        // The node itself reports the missing index or alias as OpenSearch does.
        return run_here(context, request).await;
    };
    let number = edgewit_core::routing::shard_of(id, meta.settings.number_of_shards);
    let state = context.cluster.state();
    match state.shard(&meta.uuid, number) {
        ShardState::Started(member) if member.id == context.cluster.local.id => {
            run_here(context, request).await
        }
        ShardState::Started(member) => forward(context, &member.clone(), request).await,
        ShardState::Unassigned | ShardState::Initializing(_) => {
            OpenSearchError::from(IndexError::shard_unavailable(&meta.name, number)).into_response()
        }
    }
}

/// `POST /{index}/_doc`: the coordinating node picks the id, so it knows the shard, and sends it as a `PUT`.
async fn auto_id(context: &Arc<Context>, request: Request, index: &str) -> Response {
    let id = match edgewit_core::id::generate() {
        Ok(id) => id,
        Err(err) => return OpenSearchError::from(IndexError::from(err)).into_response(),
    };
    let (mut parts, body) = request.into_parts();
    let query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    match format!("/{index}/_doc/{id}{query}").parse::<Uri>() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    parts.method = Method::PUT;
    document(context, Request::from_parts(parts, body), index, &id).await
}

/// `_reindex`: the destination is created first when it is missing, as a metadata change on the manager, so every
/// node writes into the same index; then the copy runs on every data node, each copying its own primaries.
async fn reindex(context: &Arc<Context>, request: Request) -> Response {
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

/// `_refresh`, `_delete_by_query`, `_update_by_query`, `_reindex` and `_stats`: here, then on every other live data
/// node; counts are summed.
async fn broadcast(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let rebuild = || {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        request
    };
    let here = run_here(context, rebuild()).await;
    if !here.status().is_success() {
        return here;
    }
    let state = context.cluster.state();
    let others: Vec<Member> = state
        .live_members()
        .filter(|member| member.is_data() && member.id != context.cluster.local.id)
        .cloned()
        .collect();
    let answers = futures_util::future::join_all(
        others
            .iter()
            .map(|member| forward(context, member, rebuild())),
    )
    .await;
    let (head, here_body) = here.into_parts();
    let Ok(here_body) = to_bytes(here_body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if parts.uri.path().ends_with("_refresh") {
        return Response::from_parts(head, Body::from(here_body));
    }
    let mut merged: Value = serde_json::from_slice(&here_body).unwrap_or(Value::Null);
    for answer in answers {
        if !answer.status().is_success() {
            return answer;
        }
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            continue;
        };
        if let Ok(other) = serde_json::from_slice::<Value>(&bytes) {
            sum_into(&mut merged, other);
        }
    }
    let mut response = Response::from_parts(head, Body::from(merged.to_string()));
    response.headers_mut().remove(header::CONTENT_LENGTH);
    response
}

/// Adds `other`'s counts to `into`: numbers add (`took` keeps the larger), lists concatenate, flags or.
pub fn sum_into(into: &mut Value, other: Value) {
    match (into, other) {
        (Value::Object(into), Value::Object(other)) => {
            for (key, value) in other {
                match into.get_mut(&key) {
                    Some(Value::Number(a)) if key == "took" => {
                        if let (Some(x), Some(y)) = (a.as_u64(), value.as_u64()) {
                            *a = x.max(y).into();
                        }
                    }
                    Some(existing) => sum_into(existing, value),
                    None => {
                        into.insert(key, value);
                    }
                }
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64())
                && x >= 0
                && y >= 0
            {
                *a = (x + y).into();
            }
        }
        (Value::Array(a), Value::Array(b)) => a.extend(b),
        (Value::Bool(a), Value::Bool(b)) => *a |= b,
        _ => {}
    }
}

/// Sends `request` to `member` to run there, with the state version this node holds.
pub async fn forward(context: &Context, member: &Member, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut headers = HeaderMap::new();
    for name in [header::CONTENT_TYPE, header::ACCEPT] {
        if let Some(value) = parts.headers.get(&name) {
            headers.insert(name, value.clone());
        }
    }
    if let Ok(value) = HeaderValue::from_str(&context.cluster.synced().to_string()) {
        headers.insert(STATE_VERSION, value);
    }
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    let sent = context
        .cluster
        .client
        .send(
            &member.transport,
            parts.method,
            &format!("{FORWARD}{path}"),
            &headers,
            body,
            FORWARD_TIMEOUT,
        )
        .await;
    match sent {
        Ok(reply) => {
            let mut response = Response::new(Body::from(reply.body));
            *response.status_mut() = reply.status;
            for name in [
                header::CONTENT_TYPE,
                header::HeaderName::from_static(STATE_VERSION),
            ] {
                if let Some(value) = reply.headers.get(&name) {
                    response.headers_mut().insert(name, value.clone());
                }
            }
            response
        }
        Err(err) => unavailable(&format!("node [{}] did not answer: {err}", member.name)),
    }
}

/// The state version a response carries.
fn state_version(headers: &HeaderMap) -> Option<u64> {
    headers.get(STATE_VERSION)?.to_str().ok()?.parse().ok()
}

/// OpenSearch's answer while no cluster manager is elected.
fn no_manager() -> Response {
    let error = IndexError {
        kind: edgewit_core::error::ErrorKind::ClusterBlockException,
        reason: "blocked by: [SERVICE_UNAVAILABLE/2/no cluster-manager];".to_owned(),
        ..IndexError::recovering()
    };
    OpenSearchError::from(error).into_response()
}

fn unavailable(reason: &str) -> Response {
    let error = IndexError {
        reason: reason.to_owned(),
        ..IndexError::recovering()
    };
    OpenSearchError::from(error).into_response()
}

/// `text` with `%XX` escapes decoded; invalid escapes stay as they are.
#[must_use]
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = escaped {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests;
