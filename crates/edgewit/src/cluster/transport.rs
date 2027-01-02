//! The transport (ADR 0022): what a node serves to the other nodes on `transport.port`. Raft messages, discovery
//! probes and joins, requests another node forwards for this one to run, and the shard phase of searches. With auth
//! enabled every transport request needs the cluster's token, as the HTTP API does.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::{Body, Bytes, HttpBody as _},
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, post},
};

use edgewit_cluster::traffic::Traffic;

use super::{Cluster, discovery::Join, route::Context};
use crate::{insights::between as insights, tls, workload::between};

/// What the nodes ask each other about the searches that run, and about those that cost most.
fn of_searches() -> Router<Arc<Context>> {
    Router::new()
        .route(between::PATH, post(between::endpoint))
        .route(insights::PATH, post(insights::endpoint))
        .route(insights::NOW, post(insights::now))
}

/// The transport's routes over `context`, with request bodies limited to `max_body_bytes`.
pub fn router(context: Arc<Context>, max_body_bytes: u64) -> Router {
    let nodes = Arc::clone(&context.node.nodes);
    let traffic = Arc::clone(&context.node.traffic);
    let routes = followed()
        .route("/_raft/{kind}", post(raft))
        .route("/_cluster_internal/hello", post(hello))
        .route("/_cluster_internal/join", post(join))
        .route(super::APPLIED, post(applied))
        .route(
            "/_cluster_internal/search",
            post(super::search::shard_phase),
        )
        .route(
            super::search::secured::PATH,
            post(super::search::secured::endpoint),
        )
        .route(super::search::dfs::PATH, post(super::search::dfs::endpoint))
        .route(super::report::PATH, post(super::report::endpoint))
        .route(
            super::replication::REPLICATE,
            post(super::replication::replicate),
        )
        .route(super::ingestion::KEEP, post(super::ingestion::take))
        .route(super::ingestion::SEEN, post(super::ingestion::seen))
        .route(super::recovery::RECOVER, post(super::recovery::recover))
        .route(
            super::recovery::RECOVER_MORE,
            post(super::recovery::recover_more),
        )
        .route(
            super::recovery::catch_up::CHECKPOINT,
            post(super::recovery::catch_up::checkpoint),
        )
        .route(
            super::recovery::catch_up::WRITTEN,
            post(super::recovery::catch_up::written),
        )
        .route(super::disk::PATH, post(super::disk::endpoint))
        .route(super::unwell::PATH, post(super::unwell::endpoint))
        .route(super::ccs::PATH, post(super::ccs::endpoint))
        .route(super::feed::PATH, post(super::feed::endpoint))
        .route(super::feed::PATH_AS, post(super::feed::endpoint_as))
        .route(super::validate::PATH, post(super::validate::endpoint))
        .route(super::held::PATH, post(super::held::endpoint))
        .route(super::global::PATH, post(super::global::endpoint))
        .route(super::shared::PATH, post(super::shared::endpoint))
        .route(super::logins::PATH, post(super::logins::endpoint))
        .route(
            super::recovery::log::PATH,
            post(super::recovery::log::endpoint),
        )
        .route(
            super::recovery::catch_up::CATCH_UP,
            post(super::recovery::catch_up::catch_up),
        )
        .route(
            super::replication::REFRESH,
            post(super::replication::refresh),
        )
        .merge(super::shards::routes())
        .route(
            crate::alerting::clusters::PATH,
            post(crate::alerting::clusters::endpoint),
        )
        .route(super::segments::COMMIT, post(super::segments::commit))
        .route(
            super::segments::lag::PATH,
            post(super::segments::lag::endpoint),
        )
        .route(
            crate::remote_store::stats::PATH,
            post(crate::remote_store::stats::endpoint),
        )
        .route(super::scale::UPLOAD, post(super::scale::upload))
        .route(super::segments::FILE, post(super::segments::file))
        .route(
            super::replication::PROPOSE,
            post(super::replication::propose),
        )
        .merge(of_searches())
        .with_state(Arc::clone(&context));
    let routes = crate::workload::admission::layer_between(routes, Arc::clone(&context.node));
    // The parts of a search keep the name that its client gave it, for the slow logs.
    let routes = crate::opaque_id::layer_between(routes);
    // A forwarded request is an API request: it gets the API's limit, as it would have on the node it came to.
    let forwarded = Router::new()
        .route("/_cluster_internal/forward/{*path}", any(forward))
        .route(
            &format!("{}/{{*path}}", crate::security::identity::FORWARD_AS),
            any(forward),
        )
        .with_state(context);
    crate::limits::limit_body(routes, transport_body_limit(max_body_bytes))
        .merge(crate::limits::limit_body(forwarded, max_body_bytes))
        .layer(middleware::from_fn_with_state(nodes, tls::nodes::check))
        .layer(middleware::from_fn_with_state(traffic, count))
        // `limits::limit_body` replaces axum's 2 MB default.
        .layer(axum::extract::DefaultBodyLimit::disable())
}

/// Counts a request of another node and its answer.
async fn count(State(traffic): State<Arc<Traffic>>, request: Request, next: Next) -> Response {
    let size = |body: &Body| body.size_hint().lower();
    traffic.receive(size(request.body()));
    let response = next.run(request).await;
    traffic.send(size(response.body()));
    response
}

/// What the nodes of a leader index are asked for.
fn followed() -> Router<Arc<Context>> {
    Router::new()
        .route(crate::ccr::leader::INDEX, post(crate::ccr::leader::index))
        .route(
            crate::ccr::report::LEADER_STATS,
            post(crate::ccr::report::node_leader_stats),
        )
        .route(
            crate::ccr::leader::INDICES,
            post(crate::ccr::leader::indices),
        )
        .route(
            crate::ccr::leader::CHANGES,
            post(crate::ccr::leader::changes),
        )
}

/// The body limit of the transport's own requests for an API limit of `max_body_bytes`. A primary's writes carry the documents of one `_bulk` with each source escaped as a JSON string,
/// which can grow it up to twice; a whole copy of a shard goes in parts of
/// [`super::recovery::PART_BYTES`], so it needs no more than that.
#[must_use]
pub fn transport_body_limit(max_body_bytes: u64) -> u64 {
    let part = u64::try_from(super::recovery::PART_BYTES).unwrap_or(u64::MAX);
    max_body_bytes.saturating_mul(2).max(part.saturating_mul(2))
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
    if let Err(reason) = crate::remote_store::members::check(&request.member, &cluster.local) {
        tracing::warn!("{reason}");
        return (StatusCode::BAD_REQUEST, reason).into_response();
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
    let original = parts.uri.path_and_query().map_or("", |path| path.as_str());
    // The identity of a restricted user counts only on the path that expects it.
    let as_user = original.starts_with(crate::security::identity::FORWARD_AS);
    if !as_user {
        parts.headers.remove(crate::security::identity::HEADER);
    }
    let original = original
        .strip_prefix(crate::security::identity::FORWARD_AS)
        .or_else(|| original.strip_prefix(super::route::FORWARD))
        .unwrap_or("/");
    // The transport route's own path parameters must not reach the API's handlers.
    parts.extensions = axum::http::Extensions::new();
    match original.parse() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    let mut request = Request::from_parts(parts, body);
    // A restricted user's request runs as that user here too (ADR 0040).
    if let Err(refused) = crate::security::identity::incoming(&context.cluster, &mut request) {
        return refused.into_response();
    }
    if as_user
        && request
            .extensions()
            .get::<crate::security::Caller>()
            .is_none()
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    super::route::forwarded(&context, request).await
}
