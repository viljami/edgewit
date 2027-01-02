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
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{engine::Engine, error::IndexError, index_stats};
use futures_util::future::{join, join_all};
use serde_json::Value;
use tower::ServiceExt;

use super::{Cluster, STATE_VERSION, throttled};
use crate::{copies::Indices, error::OpenSearchError, node::Node, security::identity};

mod document;
mod escape;
mod manager;
mod plugin;
mod sum;
use document::{auto_id, document};
pub use escape::{percent_decode, rewritten, routing};
pub(crate) use manager::{changing, changing_state};
pub(super) use manager::{metadata, metadata_now};
use plugin::classify_plugin;
pub use sum::{fill, sum_into};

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
    /// Changes metadata after it asked a remote cluster: runs on the cluster manager, which holds the metadata lock only
    /// for the change ([`changing`]).
    RemoteMetadata,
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
    /// `_scale`: several metadata changes (ADR 0144).
    Scale,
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
    /// One asynchronous search: on the node that has it (ADR 0320).
    AsyncSearch {
        id: String,
    },
    /// `_snapshot/{repository}/_verify`: every live node checks the shared repository.
    Verify,
    /// A scroll or point in time: on the node holding it, on every node for `_all` (ADR 0094, ADR 0095).
    Held,
    /// A SQL statement here, or the cursor of one on the node that opened it (ADR 0049).
    Sql,
    /// The tasks API: lists and cancels on every node, reads and cancels one task on the node that runs it (ADR 0098).
    Tasks,
}

/// What `method path` is.
#[must_use]
pub fn classify(method: &Method, path: &str) -> Kind {
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let write = matches!(*method, Method::PUT | Method::POST | Method::DELETE);
    match segments.as_slice() {
        ["_cluster" | "_insights", "settings"] if method == Method::PUT => Kind::Metadata,
        ["_cluster", "reroute"] | ["_remotestore", "_restore"] if method == Method::POST => {
            Kind::Metadata
        }
        ["_plugins", plugin @ ..] => classify_plugin(method, plugin, write),
        ["_cluster" | "_cat", "pending_tasks"] if method == Method::GET => Kind::Manager,
        ["_ingest" | "_search", "pipeline", _] | ["_synonyms", _] | ["_synonyms", _, _]
            if matches!(*method, Method::PUT | Method::DELETE) =>
        {
            Kind::Metadata
        }
        ["_index_template", "_simulate_index", _] | ["_index_template", "_simulate", ..]
            if *method == Method::POST =>
        {
            Kind::Local
        }
        ["_scripts", "painless", "_execute"] => Kind::Local,
        [
            "_index_template"
            | "_component_template"
            | "_template"
            | "_data_stream"
            | "_scripts"
            | "_alias"
            | "_aliases"
            | "_rules",
            ..,
        ]
        | [
            "_cluster",
            "voting_config_exclusions" | "routing" | "decommission" | "deployment",
            ..,
        ]
        | ["_snapshot", _]
        | ["_tier", "_cancel", _]
        | ["_wlm", "workload_group", ..]
        | ["_edgewit", "_forward", ..]
            if write =>
        {
            Kind::Metadata
        }
        ["_search", "scroll" | "point_in_time", ..] => Kind::Held,
        [_, "_plugins", "_asynchronous_search"] => Kind::Search,
        ["_tasks", ..] | ["_cat", "tasks"] | [_, _, "_rethrottle"] => Kind::Tasks,
        ["_bulk"] | [_, "_bulk"] => Kind::Bulk,
        ["_search" | "_count" | "_msearch"] | [_, "_search" | "_count" | "_msearch"] => {
            Kind::Search
        }
        ["_refresh" | "_stats" | "_flush" | "_forcemerge"]
        | ["_stats" | "_cache" | "_flush", _]
        | [
            _,
            "_refresh" | "_delete_by_query" | "_update_by_query" | "_stats" | "_flush"
            | "_forcemerge",
        ]
        | [_, "_stats" | "_cache" | "_flush", _] => Kind::Broadcast,
        ["_upgrade"] | [_, "_upgrade"] if method == Method::POST => Kind::Broadcast,
        [name, "_scale"] if !name.starts_with('_') && method == Method::POST => Kind::Scale,
        ["_reindex"] if method == Method::POST => Kind::Reindex,
        // The repository's directory is the same on every node: any node cleans it up or clones a snapshot.
        ["_snapshot", _, "_cleanup"] | ["_snapshot", _, _, "_clone", _] => Kind::Local,
        ["_snapshot", _, "_verify"] if method == Method::POST => Kind::Verify,
        ["_snapshot", _, _] if matches!(*method, Method::PUT | Method::POST) => Kind::Snapshot,
        ["_filecache" | "_blockcache", "prune"] => Kind::NodesStats,
        segments if super::stats::asks_nodes(segments) => Kind::NodesStats,
        ["_mget"] | [_, "_mget"] => Kind::Mget,
        [name] if !name.starts_with('_') && matches!(*method, Method::PUT | Method::DELETE) => {
            Kind::Metadata
        }
        [
            name,
            "_mapping" | "_mappings" | "_settings" | "_alias" | "_aliases" | "_rollover" | "_close"
            | "_open" | "_block" | "_tier",
            ..,
        ]
        | [name, "ingestion", "_pause" | "_resume"]
            if !name.starts_with('_') && write =>
        {
            Kind::Metadata
        }
        [index, "_doc"] if method == Method::POST => Kind::AutoId {
            index: (*index).to_owned(),
        },
        [
            ix,
            "_doc" | "_source" | "_create" | "_update" | "_explain" | "_termvectors",
            id,
        ] if !ix.starts_with('_') => Kind::Document {
            index: (*ix).to_owned(),
            id: (*id).to_owned(),
        },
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
    let router = crate::nodes::usage::layer(router, Arc::clone(&node));
    let router = crate::neural_queries::on_fields(router, &engine, &node);
    let router = crate::guards::layer(router, engine, node);
    let router = crate::error_trace::layer(crate::manager_timeout::layer(router));
    let router = crate::params::answers(router);
    crate::opaque_id::layer(crate::metrics::layer(router))
}

/// The headers with which a node says more of a request than a client may.
const BETWEEN_NODES: [&str; 8] = [
    // Which part of a snapshot a node does.
    crate::snapshot_create::PART,
    // The cluster manager's replay, which alone writes to a follower index (ADR 0087).
    crate::ccr::REPLAY,
    // A restore that makes a data stream of indices that exist (ADR 0130), or an index without its template.
    crate::data_streams::ADOPT,
    // The task of which another node runs a part (ADR 0098).
    crate::tasks::PARENT,
    // The pipelines of a write ran on another node (ADR 0157).
    super::ingest::DONE,
    // The step of a `_scale` (ADR 0144).
    crate::scale::STEP,
    // The copy of a resize, of whole documents (ADR 0365).
    crate::reindex::WHOLE,
    // Which matches of a request by query a node takes (ADR 0479).
    super::take::TAKE,
];

/// Handles a client's request.
async fn coordinate(context: &Arc<Context>, mut request: Request) -> Response {
    for name in BETWEEN_NODES {
        request.headers_mut().remove(name);
    }
    let kind = classify(request.method(), request.uri().path());
    // Reads of this node's own state (health, `_cat`, `GET /`) answer at once; anything routed by the cluster state
    // waits until this node holds the current one.
    // A request for the manager waits for that itself, for as long as it asks to.
    if !matches!(
        kind,
        Kind::Local | Kind::Metadata | Kind::RemoteMetadata | Kind::Manager
    ) && !context.cluster.wait_caught_up().await
    {
        return unavailable("this node has not caught up with the cluster state");
    }
    match kind {
        // A search fans out from its own handler, which sees the cluster ([`super::search`]).
        Kind::Local => run_here(context, request).await,
        Kind::Search => super::held::route::search(context, request).await,
        Kind::Metadata | Kind::RemoteMetadata | Kind::Manager => metadata(context, request).await,
        Kind::Document { index, id } => {
            document(context, request, &index, &percent_decode(&id)).await
        }
        Kind::AutoId { index } => auto_id(context, request, &index).await,
        Kind::Scale => super::scale::run(context, request).await,
        Kind::Bulk => super::bulk::run(context, request).await,
        Kind::Mget => super::mget::run(context, request).await,
        Kind::Broadcast => broadcast(context, request).await,
        Kind::Reindex => super::copy::reindex(context, request).await,
        Kind::Snapshot => super::copy::snapshot(context, request).await,
        Kind::NodesStats => super::stats::nodes(context, request).await,
        Kind::AsyncSearch { id } => super::async_search::run(context, request, &id).await,
        Kind::Verify => super::verify::run(context, request).await,
        Kind::Held => super::held::route::run(context, request).await,
        Kind::Sql => super::held::route::sql(context, request).await,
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
    if matches!(
        classify(request.method(), request.uri().path()),
        Kind::Metadata | Kind::RemoteMetadata | Kind::Scale
    ) {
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

/// `_refresh`, `_delete_by_query`, `_update_by_query`, `_reindex`, `_stats`: here, then on each other data node.
pub(super) async fn broadcast(context: &Arc<Context>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if super::background::asked(&parts.uri) {
        return super::background::run(context, parts, body).await;
    }
    let state = context.cluster.state();
    let others: Vec<Member> = state
        .live_members()
        .filter(|member| member.is_data() && member.id != context.cluster.local.id)
        .cloned()
        .collect();
    let limit = throttled::limit(&parts.uri);
    parts.uri = throttled::shared(&parts.uri, throttled::sharers(context, &others));
    let rebuild = || {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        *request.extensions_mut() = parts.extensions.clone();
        request
    };
    let takes = if super::background::is_job(&parts.uri) {
        match super::take::agree(context, &others, rebuild, FORWARD_TIMEOUT).await {
            Ok(takes) => takes,
            Err(refused) => return refused,
        }
    } else {
        None
    };
    let rebuild = |at| super::take::told(rebuild(), takes.as_deref(), at);
    let ask_others = |timeout| {
        let others = (1..).zip(&others);
        join_all(others.map(|(at, member)| forward_for(context, member, rebuild(at), timeout)))
    };
    let (mut here, early) = if limit.is_some() {
        // The parts share a rate, so they have to run at the same time.
        let others = ask_others(super::background::PART_TIMEOUT);
        let (here, others) = join(run_here(context, rebuild(0)), others).await;
        (here, Some(others))
    } else {
        (run_here(context, rebuild(0)).await, None)
    };
    let copies = here.extensions_mut().remove::<Indices>();
    if copies.is_none() && !here.status().is_success() {
        return here;
    }
    let answers = match early {
        Some(answers) => answers,
        None => ask_others(FORWARD_TIMEOUT).await,
    };
    if let Some(indices) = copies {
        let others = others.iter().zip(answers);
        return super::copies::merge(&state, &parts.uri, indices, here, others).await;
    }
    let (head, here_body) = here.into_parts();
    let Ok(here_body) = to_bytes(here_body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut merged: Value = serde_json::from_slice(&here_body).unwrap_or(Value::Null);
    let is_stats = parts.uri.path().split('/').any(|part| part == "_stats");
    for answer in answers {
        if !answer.status().is_success() {
            return answer;
        }
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            continue;
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(other) if is_stats => index_stats::add(&mut merged, &other),
            Ok(other) => sum_into(&mut merged, other),
            Err(_) => {}
        }
    }
    if let Some(rate) = limit {
        throttled::whole(&mut merged, rate);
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
    let mut headers = crate::opaque_id::headers();
    let between = BETWEEN_NODES.map(header::HeaderName::from_static);
    for name in [header::CONTENT_TYPE, header::ACCEPT]
        .into_iter()
        .chain(between)
    {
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
                header::LOCATION,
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
