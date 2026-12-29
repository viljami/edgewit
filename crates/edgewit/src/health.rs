//! `GET /_cluster/health`: OpenSearch's cluster health API for one node (ADR 0019). Every primary shard is on this
//! node; a replica can never be assigned, since a node does not hold a copy of its own shards. So the cluster is red
//! while recovery replays the shards, yellow when an index asks for replicas, and green otherwise, as a one-node
//! OpenSearch reports it.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::{Value, json};

use self::waits::Waits;
use crate::{
    cluster::Cluster, error::OpenSearchError, index_options, indices::blocking, node::Node, params,
    render,
};

/// The parameters this route accepts besides the global ones.
const ALLOWED: &[&str] = &[
    "wait_for_status",
    "timeout",
    "local",
    "level",
    "awareness_attribute",
    "cluster_manager_timeout",
    "wait_for_nodes",
    "wait_for_active_shards",
    "wait_for_no_relocating_shards",
    "wait_for_no_initializing_shards",
    "wait_for_events",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
    "ensure_node_weighed_in",
];

pub use self::counts::{Health, Status};

/// How long `wait_for_status` waits by default: OpenSearch's `timeout` default.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Asks for an error when this node takes no searches of its own.
const ENSURE: &str = "ensure_node_weighed_in";

/// How often a waiting request looks again.
const POLL: Duration = Duration::from_millis(100);

/// An index's health on one node: yellow when it asks for more copies, which one node cannot assign.
#[must_use]
pub fn index_status(meta: &IndexMeta) -> &'static str {
    if meta.settings.copies() > 1 {
        "yellow"
    } else {
        "green"
    }
}

/// Handles `GET /_cluster/health`. Waits up to `timeout` (30 s by default) for the status, nodes and shards that the
/// `wait_for_*` parameters name, and answers 408 with `timed_out` when one is not reached, as OpenSearch does.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_cluster/health",
    responses((status = 200, description = "Cluster health.", content_type = "application/json"))
)]
pub async fn health(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, None, &uri, &query).await
}

/// Handles `GET /_cluster/health/{index}`: the health of the indices `index` names, red while one is missing, as
/// [`health`] waits and answers.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_cluster/health/{index}",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The health of those indices.", content_type = "application/json"))
)]
pub async fn health_of(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, Some(index), &uri, &query).await
}

async fn answer(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, ALLOWED)?;
    let pretty = render::is_pretty(query)?;
    let level = validate(query)?;
    let waits = Waits::parse(query)?;
    let attribute = params::last(query, "awareness_attribute");
    check_awareness(level, attribute, expr.is_some())?;
    // OpenSearch checks them and waits for a missing index all the same.
    index_options::flag(query, "ignore_unavailable")?;
    index_options::flag(query, "allow_no_indices")?;
    let expr = expr.map(|expr| crate::wildcards::hidden_by_default(query, expr));
    let timeout = params::last(query, "timeout")
        .and_then(params::duration)
        .unwrap_or(DEFAULT_TIMEOUT);
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let (health, indices) = measure(&engine, cluster.as_ref(), expr.as_deref(), level).await?;
        // A named index that does not exist yet is waited for, as OpenSearch does.
        let reached = indices.is_some() && waits.met(&health);
        if reached && params::boolean(query, ENSURE)? == Some(true) {
            check_weighed_in(node)?;
        }
        if reached || tokio::time::Instant::now() >= deadline {
            let mut body = body(node, &health, !reached);
            if let Some(Some(indices)) = indices {
                body["indices"] = indices;
            }
            if level == Level::Awareness {
                let state = cluster.as_ref().map(|cluster| cluster.state());
                body["awareness_attributes"] =
                    awareness::attributes(node, state.as_deref(), &health, attribute);
            }
            queue(&mut body, &crate::pending_tasks::pending(cluster.as_ref()));
            let mut response = render::json(&body, pretty);
            if !reached {
                *response.status_mut() = StatusCode::REQUEST_TIMEOUT;
            }
            return Ok(response);
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The cluster's health with each index's, as `GET /_cluster/health?level=indices` answers it at once.
///
/// # Errors
///
/// The indices cannot be read.
pub(crate) async fn current(
    engine: &Arc<Engine>,
    node: &Node,
    cluster: Option<&Arc<Cluster>>,
) -> Result<Value, Response> {
    let (health, indices) = measure(engine, cluster, None, Level::Indices).await?;
    let mut body = body(node, &health, false);
    if let Some(Some(indices)) = indices {
        body["indices"] = indices;
    }
    queue(&mut body, &crate::pending_tasks::pending(cluster));
    Ok(body)
}

/// The health of the cluster, or of the indices `expr` names, and at `level` that of its parts. The second
/// part is none while a named index is missing: the health is then red with no shards.
async fn measure(
    engine: &Arc<Engine>,
    cluster: Option<&Arc<Cluster>>,
    expr: Option<&str>,
    level: Level,
) -> Result<(Health, Option<Option<Value>>), Response> {
    let (engine, cluster, expr) = (
        Arc::clone(engine),
        cluster.cloned(),
        expr.map(str::to_owned),
    );
    blocking(move || {
        let catalog = engine.catalog();
        let cluster = cluster.as_deref();
        let metas = match expr.as_deref().map(|expr| catalog.resolve(expr)) {
            None => catalog.list(),
            Some(Ok(names)) => names.iter().filter_map(|name| catalog.get(name)).collect(),
            Some(Err(_)) => {
                let mut health = Health::of_some(&engine, cluster, &[]);
                health.status = Status::Red;
                return Ok((health, None));
            }
        };
        let health = match (expr, cluster) {
            (None, Some(cluster)) => Health::of_cluster(&cluster.state()),
            _ => Health::of_some(&engine, cluster, &metas),
        };
        let indices = Some((level >= Level::Indices).then(|| {
            metas
                .iter()
                .map(|meta| {
                    let one = Health::of_some(&engine, cluster, std::slice::from_ref(meta));
                    let mut body = index_body(meta, &one);
                    if level == Level::Shards {
                        body["shards"] = shard_bodies(&engine, cluster, meta);
                    }
                    (meta.name.clone(), body)
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        }));
        Ok((health, indices))
    })
    .await
    .map_err(IntoResponse::into_response)
}

/// The entries of the shards of `meta` with `level=shards`, by number.
fn shard_bodies(engine: &Engine, cluster: Option<&Cluster>, meta: &IndexMeta) -> Value {
    (0..meta.settings.number_of_shards)
        .map(|number| {
            let health = Health::of_shard(engine, cluster, meta, number);
            let body = json!({
                "status": health.status.as_str(),
                "primary_active": health.primaries > 0,
                "active_shards": health.active,
                "relocating_shards": health.relocating,
                "initializing_shards": health.initializing,
                "unassigned_shards": health.unassigned,
            });
            (number.to_string(), body)
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// One index's entry under `indices` with `level=indices`.
fn index_body(meta: &IndexMeta, health: &Health) -> Value {
    json!({
        "status": health.status.as_str(),
        "number_of_shards": meta.settings.number_of_shards,
        "number_of_replicas": meta.settings.number_of_replicas,
        "active_primary_shards": health.primaries,
        "active_shards": health.active,
        "relocating_shards": health.relocating,
        "initializing_shards": health.initializing,
        "unassigned_shards": health.unassigned,
    })
}

/// The queue's part of the health body: how many tasks wait on the cluster manager, and for how long the oldest has.
fn queue(body: &mut Value, tasks: &[crate::cluster::tasks::Pending]) {
    let longest = tasks
        .iter()
        .map(|task| task.time_in_queue.as_millis())
        .max()
        .unwrap_or(0);
    body["number_of_pending_tasks"] = tasks.len().into();
    body["task_max_waiting_in_queue_millis"] = u64::try_from(longest).unwrap_or(u64::MAX).into();
}

/// The health body.
fn body(node: &Node, health: &Health, timed_out: bool) -> Value {
    json!({
        "cluster_name": node.cluster_name,
        "status": health.status.as_str(),
        "timed_out": timed_out,
        "number_of_nodes": health.nodes,
        "number_of_data_nodes": health.data_nodes,
        "discovered_cluster_manager": true,
        "discovered_master": true,
        "active_primary_shards": health.primaries,
        "active_shards": health.active,
        "relocating_shards": health.relocating,
        "initializing_shards": health.initializing,
        "unassigned_shards": health.unassigned,
        "delayed_unassigned_shards": health.delayed,
        "number_of_pending_tasks": 0,
        "number_of_in_flight_fetch": 0,
        "task_max_waiting_in_queue_millis": 0,
        "active_shards_percent_as_number": health.active_percent(),
    })
}

/// What the answer details besides the cluster's health.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Cluster,
    Awareness,
    Indices,
    Shards,
}

/// Checks the values of the accepted parameters, with OpenSearch's wording. Returns the `level`.
fn validate(query: &[(String, String)]) -> Result<Level, OpenSearchError> {
    params::time_value(query, "timeout")?;
    params::time_value(query, "cluster_manager_timeout")?;
    let is_local = params::boolean(query, "local")? == Some(true);
    if params::boolean(query, ENSURE)? == Some(true) && !is_local {
        let why = "not a local request to ensure local node commissioned or weighed in";
        return Err(IndexError::validation(why).into());
    }
    // OpenSearch reads any other level as `cluster`.
    let level = match params::last(query, "level") {
        Some("indices") => Level::Indices,
        Some("shards") => Level::Shards,
        Some("awareness_attributes") => Level::Awareness,
        _ => Level::Cluster,
    };
    Ok(level)
}

/// Refuses the request on a node that was taken out of the cluster, and on a data node whose weight is 0 (ADR 0211), so
/// that a load balancer that asks for the health of each node sends it nothing.
fn check_weighed_in(node: &Node) -> Result<(), OpenSearchError> {
    let is_out = node.decommission.get();
    if is_out.is_some_and(|going| going.cuts(&node.attributes)) {
        let kind = ErrorKind::NodeDecommissionedException;
        return Err(IndexError::of(kind, "local node is decommissioned").into());
    }
    if node.roles.iter().any(|role| role == "data") && node.weighted.get().is_away(&node.attributes)
    {
        let kind = ErrorKind::NodeWeighedAwayException;
        return Err(IndexError::of(kind, "local node is weighed away").into());
    }
    Ok(())
}

/// Refuses an awareness attribute without its level, and both for the health of indices.
fn check_awareness(
    level: Level,
    attribute: Option<&str>,
    of_indices: bool,
) -> Result<(), OpenSearchError> {
    let refused = match (level, attribute) {
        (Level::Awareness, _) if of_indices => {
            "awareness_attribute is not a supported parameter with index health"
        }
        (Level::Awareness, _) | (_, None) => return Ok(()),
        _ => "level=awareness_attributes is required with awareness_attribute parameter",
    };
    Err(IndexError::validation(refused).into())
}

mod awareness;
mod counts;
#[cfg(test)]
mod tests;
mod waits;
