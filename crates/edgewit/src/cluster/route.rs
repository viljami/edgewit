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
use crate::{error::OpenSearchError, node::Node, security::identity};

mod escape;
mod manager;
mod sum;
pub use escape::{percent_decode, routing};
pub(super) use manager::{metadata, metadata_now};
pub use sum::sum_into;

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
    /// Read from the cluster manager's own memory: its pending tasks.
    Manager,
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
    /// Runs on every data node: `_refresh`, `_flush`, `_forcemerge`, `_cache/clear`, `_delete_by_query`,
    /// `_update_by_query` and `_stats`.
    Broadcast,
    /// `_reindex`: creates a missing destination, then runs on every data node.
    Reindex,
    /// A new snapshot: every data node writes its primaries, then this node describes it (ADR 0025).
    Snapshot,
    /// Runs on every node it selects.
    NodesStats,
    /// `_snapshot/{repository}/_verify`: every live node checks the shared repository.
    Verify,
    /// A scroll or point in time: on the node holding it, on every node for `_all` (ADR 0094, ADR 0095).
    Held,
    /// The tasks API: lists and cancels on every node, reads and cancels one task on the node that runs it (ADR 0098).
    Tasks,
}

/// What `method path` is.
#[must_use]
pub fn classify(method: &Method, path: &str) -> Kind {
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let write = matches!(*method, Method::PUT | Method::POST | Method::DELETE);
    match segments.as_slice() {
        ["_cluster", "settings"] if method == Method::PUT => Kind::Metadata,
        ["_cluster", "reroute"] if method == Method::POST => Kind::Metadata,
        ["_cluster" | "_cat", "pending_tasks"]
        | [
            "_plugins",
            "_replication",
            "autofollow_stats" | "follower_stats",
        ] if method == Method::GET => Kind::Manager,
        ["_cluster", "voting_config_exclusions"] | ["_snapshot", _] if write => Kind::Metadata,
        ["_ingest", "pipeline", _] if matches!(*method, Method::PUT | Method::DELETE) => {
            Kind::Metadata
        }
        [
            "_index_template" | "_component_template" | "_data_stream",
            ..,
        ]
        | ["_aliases"]
        | ["_plugins", "_ism" | "_rollup" | "_sm" | "_replication", ..]
        | ["_edgewit", "_forward", ..]
            if write =>
        {
            Kind::Metadata
        }
        ["_search", "scroll" | "point_in_time", ..] => Kind::Held,
        ["_tasks", ..] => Kind::Tasks,
        ["_bulk"] | [_, "_bulk"] => Kind::Bulk,
        ["_search" | "_count" | "_msearch"] | [_, "_search" | "_count" | "_msearch"] => {
            Kind::Search
        }
        ["_refresh" | "_stats" | "_flush" | "_forcemerge"]
        | ["_stats" | "_cache", _]
        | [
            _,
            "_refresh" | "_delete_by_query" | "_update_by_query" | "_stats" | "_flush"
            | "_forcemerge",
        ]
        | [_, "_stats" | "_cache", _] => Kind::Broadcast,
        ["_reindex"] if method == Method::POST => Kind::Reindex,
        // The repository's directory is the same on every node: any node cleans it up or clones a snapshot.
        ["_snapshot", _, "_cleanup"] | ["_snapshot", _, _, "_clone", _] => Kind::Local,
        ["_snapshot", _, "_verify"] if method == Method::POST => Kind::Verify,
        ["_snapshot", _, _] if matches!(*method, Method::PUT | Method::POST) => Kind::Snapshot,
        ["_nodes", "stats", ..] | ["_nodes", _, "stats", ..] => Kind::NodesStats,
        ["_mget"] | [_, "_mget"] => Kind::Mget,
        [name] if !name.starts_with('_') && matches!(*method, Method::PUT | Method::DELETE) => {
            Kind::Metadata
        }
        [
            name,
            "_mapping" | "_mappings" | "_settings" | "_alias" | "_aliases" | "_rollover" | "_close"
            | "_open",
            ..,
        ] if !name.starts_with('_') && write => Kind::Metadata,
        [index, "_doc"] if method == Method::POST => Kind::AutoId {
            index: (*index).to_owned(),
        },
        [ix, "_doc" | "_create" | "_update" | "_explain", id] if !ix.starts_with('_') => {
            Kind::Document {
                index: (*ix).to_owned(),
                id: (*id).to_owned(),
            }
        }
        _ => Kind::Local,
    }
}

/// The public API of a node in a cluster.
pub fn router(context: Arc<Context>) -> Router {
    let (engine, node) = (Arc::clone(&context.engine), Arc::clone(&context.node));
    let router = Router::new().fallback(move |request: Request| {
        let context = Arc::clone(&context);
        async move { coordinate(&context, request).await }
    });
    let router = crate::guards::layer(router, engine, node);
    crate::filter_path::layer(crate::manager_timeout::layer(router))
}

/// Handles a client's request.
async fn coordinate(context: &Arc<Context>, mut request: Request) -> Response {
    // Only a coordinating node says which part of a snapshot a node does.
    request.headers_mut().remove(crate::snapshot_create::PART);
    // Only the cluster manager's replay writes to a follower index (ADR 0087).
    request.headers_mut().remove(crate::ccr::REPLAY);
    // Only a node's restore makes a data stream of indices that exist (ADR 0130).
    request.headers_mut().remove(crate::data_streams::ADOPT);
    // Only a coordinating node runs a part of its task on another node (ADR 0098).
    request.headers_mut().remove(crate::tasks::PARENT);
    let kind = classify(request.method(), request.uri().path());
    // Reads of this node's own state (health, `_cat`, `GET /`) answer at once; anything routed by the cluster state
    // waits until this node holds the current one.
    // A request for the manager waits for that itself, for as long as it asks to.
    if !matches!(kind, Kind::Local | Kind::Metadata | Kind::Manager)
        && !context.cluster.wait_caught_up().await
    {
        return unavailable("this node has not caught up with the cluster state");
    }
    match kind {
        // A search fans out from its own handler, which sees the cluster ([`super::search`]).
        Kind::Local => run_here(context, request).await,
        Kind::Search => super::held::route::search(context, request).await,
        Kind::Metadata | Kind::Manager => metadata(context, request).await,
        Kind::Document { index, id } => {
            document(context, request, &index, &percent_decode(&id)).await
        }
        Kind::AutoId { index } => auto_id(context, request, &index).await,
        Kind::Bulk => super::bulk::run(context, request).await,
        Kind::Mget => super::mget::run(context, request).await,
        Kind::Broadcast => broadcast(context, request).await,
        Kind::Reindex => super::copy::reindex(context, request).await,
        Kind::Snapshot => super::copy::snapshot(context, request).await,
        Kind::NodesStats => super::stats::nodes(context, request).await,
        Kind::Verify => super::verify::run(context, request).await,
        Kind::Held => super::held::route::run(context, request).await,
        Kind::Tasks => super::running::run(context, request).await,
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
        return manager::forwarded(context, request).await;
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

/// A request on one document: on the node holding its shard.
async fn document(context: &Arc<Context>, request: Request, index: &str, id: &str) -> Response {
    let catalog = context.engine.catalog();
    let name = percent_decode(index);
    // As in OpenSearch, an update creates an index but no data stream.
    let updates = request.uri().path().contains("/_update/");
    if creates(&request)
        && !(updates && context.engine.streams_by_template(&name).unwrap_or(false))
        && let Err(response) =
            super::bulk::create_missing(context, request.headers(), [&*name]).await
    {
        return response;
    }
    let meta = catalog
        .write_index(&name)
        .or_else(|_| catalog.single_index(&name))
        .ok()
        .and_then(|name| catalog.get(&name));
    let Some(meta) = meta else {
        // The node itself reports the missing index or alias as OpenSearch does.
        return run_here(context, request).await;
    };
    let routing = routing(request.uri());
    let routed = routing.as_deref().unwrap_or(id);
    let number = edgewit_core::routing::shard_of(routed, meta.settings.number_of_shards);
    let state = super::bulk::placed(context, &meta.uuid).await;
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

/// Whether `request`, on one document, may create its index (ADR 0124): a write, but no delete.
fn creates(request: &Request) -> bool {
    matches!(*request.method(), Method::PUT | Method::POST)
        && !request.uri().path().contains("/_explain/")
}

/// `POST /{index}/_doc`: the coordinating node picks the id, so it knows the shard, and sends it as a `PUT`.
async fn auto_id(context: &Arc<Context>, request: Request, index: &str) -> Response {
    let id = match edgewit_core::id::document() {
        Ok(id) => id,
        Err(err) => return OpenSearchError::from(IndexError::from(err)).into_response(),
    };
    let (mut parts, body) = request.into_parts();
    let mut query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    if creates_only(context, index, &query) {
        query.push_str(if query.is_empty() { "?" } else { "&" });
        query.push_str("op_type=create");
    }
    match format!("/{index}/_doc/{id}{query}").parse::<Uri>() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    parts.method = Method::PUT;
    document(context, Request::from_parts(parts, body), index, &id).await
}

/// Whether a write to `index` under a generated id must say that it creates: a data stream takes no other. Nodes
/// that do not know `op_type` know no data streams either.
fn creates_only(context: &Context, index: &str, query: &str) -> bool {
    let name = percent_decode(index);
    let stated = query
        .trim_start_matches('?')
        .split('&')
        .any(|pair| pair.split('=').next() == Some("op_type"));
    if stated {
        return false;
    }
    let catalog = context.engine.catalog();
    catalog
        .write_index(&name)
        .ok()
        .and_then(|name| catalog.get(&name))
        .map_or_else(
            || context.engine.streams_by_template(&name).unwrap_or(false),
            |meta| meta.data_stream.is_some(),
        )
}

/// `_refresh`, `_delete_by_query`, `_update_by_query`, `_reindex`, `_stats`: here, then on each other data node.
pub(super) async fn broadcast(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if super::background::asked(&parts.uri) {
        return super::background::run(context, parts, body).await;
    }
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
    // These count the shards from the catalog, which every node has: this node's answer is the cluster's.
    let path = parts.uri.path();
    if ["_refresh", "_flush", "_forcemerge", "_cache/clear"]
        .iter()
        .any(|end| path.ends_with(end))
    {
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

/// Sends `request` to `member` to run there, with the state version this node holds.
pub async fn forward(context: &Context, member: &Member, request: Request) -> Response {
    forward_for(context, member, request, FORWARD_TIMEOUT).await
}

/// [`forward`], waiting up to `timeout` for the answer.
pub async fn forward_for(
    context: &Context,
    member: &Member,
    request: Request,
    timeout: Duration,
) -> Response {
    send(context, member, request, timeout)
        .await
        .unwrap_or_else(|failed| failed.response)
}

/// A request that got no answer from the node it was sent to.
struct Failed {
    /// Whether the node could not be reached, so it never saw the request.
    unreachable: bool,
    response: Response,
}

/// [`forward_for`], telling a node that did not answer from one that did.
async fn send(
    context: &Context,
    member: &Member,
    request: Request,
    timeout: Duration,
) -> Result<Response, Failed> {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    let mut headers = HeaderMap::new();
    let part = header::HeaderName::from_static(crate::snapshot_create::PART);
    let replaying = header::HeaderName::from_static(crate::ccr::REPLAY);
    let parent = header::HeaderName::from_static(crate::tasks::PARENT);
    let adopting = header::HeaderName::from_static(crate::data_streams::ADOPT);
    for name in [
        header::CONTENT_TYPE,
        header::ACCEPT,
        part,
        replaying,
        parent,
        adopting,
    ] {
        if let Some(value) = parts.headers.get(&name) {
            headers.insert(name, value.clone());
        }
    }
    if let Ok(value) = HeaderValue::from_str(&context.cluster.synced().to_string()) {
        headers.insert(STATE_VERSION, value);
    }
    let prefix =
        match identity::outgoing(FORWARD, parts.uri.path(), &parts.extensions, &mut headers) {
            Ok(prefix) => prefix,
            Err(refused) => return Ok(refused.into_response()),
        };
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    let path = format!("{prefix}{path}");
    let sent = context.cluster.client.send(
        &member.transport,
        parts.method,
        &path,
        &headers,
        body,
        timeout,
    );
    let sent = context.cluster.unless_gone(&member.id, sent).await;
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
            Ok(response)
        }
        Err(err) => Err(Failed {
            unreachable: err.unreachable,
            response: unavailable(&format!("node [{}] did not answer: {err}", member.name)),
        }),
    }
}

/// The state version a response carries.
fn state_version(headers: &HeaderMap) -> Option<u64> {
    headers.get(STATE_VERSION)?.to_str().ok()?.parse().ok()
}

pub(super) fn unavailable(reason: &str) -> Response {
    let error = IndexError {
        reason: reason.to_owned(),
        ..IndexError::recovering()
    };
    OpenSearchError::from(error).into_response()
}

#[cfg(test)]
mod tests;
