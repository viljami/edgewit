//! `GET /_cat/health`, `GET /_cat/nodes` and `GET /_cat/shards[/{index}]` for one node (ADR 0019).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-health/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-nodes/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-shards/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{catalog::IndexMeta, engine::Engine};

use super::{PARAMS, answer, bytes_text, epoch_and_time};
use crate::{health::Health, indices::blocking, node::Node, params};

/// `_cat/health`'s columns, in OpenSearch's order.
const HEALTH: [&str; 15] = [
    "epoch",
    "timestamp",
    "cluster",
    "status",
    "node.total",
    "node.data",
    "discovered_cluster_manager",
    "shards",
    "pri",
    "relo",
    "init",
    "unassign",
    "pending_tasks",
    "max_task_wait_time",
    "active_shards_percent",
];

/// `_cat/nodes`' columns, in OpenSearch's order. The JVM and OS gauges are `-`: Edgewit has no JVM heap to report.
const NODES: [&str; 11] = [
    "ip",
    "heap.percent",
    "ram.percent",
    "cpu",
    "load_1m",
    "load_5m",
    "load_15m",
    "node.role",
    "node.roles",
    "cluster_manager",
    "name",
];

/// `_cat/shards`' columns, in OpenSearch's order.
const SHARDS: [&str; 8] = [
    "index", "shard", "prirep", "state", "docs", "store", "ip", "node",
];

/// Handles `GET /_cat/health`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/health",
    responses((status = 200, description = "The cluster's health as one row."))
)]
pub async fn health(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let health = blocking(move || Ok(Health::of(&engine))).await?;
    let (epoch, timestamp) = epoch_and_time();
    answer(&query, "health", &HEALTH, &[health], |health, column| {
        Some(match column {
            "epoch" => epoch.clone(),
            "timestamp" => timestamp.clone(),
            "cluster" => node.cluster_name.clone(),
            "status" => health.status.as_str().to_owned(),
            "node.total" | "node.data" => "1".to_owned(),
            "discovered_cluster_manager" => "true".to_owned(),
            "shards" => health.active.to_string(),
            "pri" => health.primaries.to_string(),
            "init" => health.initializing.to_string(),
            "unassign" => health.unassigned.to_string(),
            "max_task_wait_time" => "-".to_owned(),
            "active_shards_percent" => format!("{:.1}%", health.active_percent()),
            _ => "0".to_owned(),
        })
    })
}

/// Handles `GET /_cat/nodes`: this node.
///
/// # Errors
///
/// As [`health`].
#[utoipa::path(
    get,
    path = "/_cat/nodes",
    responses((status = 200, description = "The nodes, one row each."))
)]
pub async fn nodes(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[PARAMS, &["full_id"]].concat())?;
    params::boolean(&query, "full_id")?;
    answer(&query, "nodes", &NODES, &[node], |node, column| {
        Some(match column {
            "ip" => node.publish_address().ip().to_string(),
            "node.role" => node.role_letters(),
            "node.roles" => node.sorted_roles().join(","),
            "cluster_manager" => "*".to_owned(),
            "name" => node.name.clone(),
            _ => "-".to_owned(),
        })
    })
}

/// One copy of a shard: a started primary with its documents and size, or a replica no node can hold.
struct ShardCopy {
    meta: IndexMeta,
    shard: u32,
    primary: Option<(u64, u64)>,
}

/// Handles `GET /_cat/shards`: every shard copy of every index.
///
/// # Errors
///
/// As [`health`].
#[utoipa::path(
    get,
    path = "/_cat/shards",
    responses((status = 200, description = "Every shard copy, one row each."))
)]
pub async fn shards_all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    shards(engine, &node, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/shards/{index}`: the shard copies of the indices an expression resolves to.
///
/// # Errors
///
/// As [`health`], and a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/_cat/shards/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The shard copies, one row each."))
)]
pub async fn shards_some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    shards(engine, &node, index, &uri, &query).await
}

async fn shards(
    engine: Arc<Engine>,
    node: &Node,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let copies = blocking(move || {
        let mut copies = Vec::new();
        for (meta, shard) in engine.targets(&expr)? {
            let primary = (shard.searcher().num_docs(), shard.size_on_disk());
            for _ in 0..meta.settings.number_of_replicas {
                copies.push(ShardCopy {
                    meta: meta.clone(),
                    shard: shard.number(),
                    primary: None,
                });
            }
            copies.push(ShardCopy {
                meta,
                shard: shard.number(),
                primary: Some(primary),
            });
        }
        // OpenSearch lists by index and shard, the primary before its replicas.
        copies.sort_by(|a, b| {
            (&a.meta.name, a.shard, a.primary.is_none()).cmp(&(
                &b.meta.name,
                b.shard,
                b.primary.is_none(),
            ))
        });
        Ok(copies)
    })
    .await?;
    let ip = node.publish_address().ip().to_string();
    answer(query, "shards", &SHARDS, &copies, |copy, column| {
        match (column, copy.primary) {
            ("index", _) => Some(copy.meta.name.clone()),
            ("shard", _) => Some(copy.shard.to_string()),
            ("prirep", Some(_)) => Some("p".to_owned()),
            ("prirep", None) => Some("r".to_owned()),
            ("state", Some(_)) => Some("STARTED".to_owned()),
            ("state", None) => Some("UNASSIGNED".to_owned()),
            ("docs", Some((docs, _))) => Some(docs.to_string()),
            ("store", Some((_, bytes))) => Some(bytes_text(bytes)),
            ("ip", Some(_)) => Some(ip.clone()),
            ("node", Some(_)) => Some(node.name.clone()),
            _ => None,
        }
    })
}
