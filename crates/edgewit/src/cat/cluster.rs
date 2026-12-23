//! `GET /_cat/health`, `GET /_cat/nodes` and `GET /_cat/shards[/{index}]` for one node (ADR 0019).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-health/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-nodes/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-shards/>

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_cluster::state::ShardState;
use edgewit_core::{catalog::IndexMeta, engine::Engine};

use super::{PARAMS, answer, epoch_and_time};
use crate::{
    cluster::{Cluster, shards::Figures},
    health::Health,
    indices::blocking,
    node::Node,
    params,
};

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
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let health = Health::current(engine, cluster.as_deref()).await?;
    let (epoch, timestamp) = epoch_and_time();
    answer(&query, "health", &HEALTH, &[health], |health, column| {
        Some(match column {
            "epoch" => epoch.clone(),
            "timestamp" => timestamp.clone(),
            "cluster" => node.cluster_name.clone(),
            "status" => health.status.as_str().to_owned(),
            "node.total" => health.nodes.to_string(),
            "node.data" => health.data_nodes.to_string(),
            "discovered_cluster_manager" => "true".to_owned(),
            "shards" => health.active.to_string(),
            "pri" => health.primaries.to_string(),
            "init" => health.initializing.to_string(),
            "relo" => health.relocating.to_string(),
            "unassign" => health.unassigned.to_string(),
            "max_task_wait_time" => "-".to_owned(),
            "active_shards_percent" => format!("{:.1}%", health.active_percent()),
            _ => "0".to_owned(),
        })
    })
}

/// Handles `GET /_cat/nodes`: this node, or every live member of its cluster.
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
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[PARAMS, &["full_id"]].concat())?;
    params::boolean(&query, "full_id")?;
    let rows: Vec<NodeRow> = match &cluster {
        Some(cluster) => {
            let manager = cluster.manager().map(|member| member.id);
            cluster
                .state()
                .live_members()
                .map(|member| NodeRow {
                    ip: host_of(&member.http),
                    roles: member.roles.clone(),
                    manager: manager.as_ref() == Some(&member.id),
                    name: member.name.clone(),
                })
                .collect()
        }
        None => vec![NodeRow {
            ip: node.publish_address().ip().to_string(),
            roles: node.sorted_roles(),
            manager: true,
            name: node.name.clone(),
        }],
    };
    answer(&query, "nodes", &NODES, &rows, |row, column| {
        Some(match column {
            "ip" => row.ip.clone(),
            "node.role" => crate::node::role_letters(&row.roles),
            "node.roles" => row.roles.join(","),
            "cluster_manager" => if row.manager { "*" } else { "-" }.to_owned(),
            "name" => row.name.clone(),
            _ => "-".to_owned(),
        })
    })
}

/// One row of `_cat/nodes`.
struct NodeRow {
    ip: String,
    roles: Vec<String>,
    manager: bool,
    name: String,
}

/// The host of a `host:port` address.
pub(crate) fn host_of(address: &str) -> String {
    address
        .rsplit_once(':')
        .map_or(address, |(host, _)| host)
        .trim_matches(['[', ']'])
        .to_owned()
}

/// One copy of a shard: a primary or a replica, its state, its node when it has one, and its documents and size when
/// that node reports them.
struct ShardCopy {
    meta: IndexMeta,
    shard: u32,
    primary: bool,
    state: &'static str,
    placed: Option<Placed>,
    figures: Option<Figures>,
}

/// The node a shard copy is on.
#[derive(Clone)]
struct Placed {
    ip: String,
    node: String,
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
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let every = edgewit_core::catalog::with_hidden("_all");
    shards(engine, &node, cluster, every, &uri, &query).await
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
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    shards(engine, &node, cluster, index, &uri, &query).await
}

async fn shards(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &[PARAMS, &["bytes"]].concat())?;
    let mut copies = if let Some(cluster) = cluster {
        cluster_copies(&cluster, engine, &expr).await?
    } else {
        let here = Placed {
            ip: node.publish_address().ip().to_string(),
            node: node.name.clone(),
        };
        blocking(move || {
            let mut copies = Vec::new();
            engine.catalog().resolve_for(&expr, Level::MetadataRead)?;
            for (meta, shard) in engine.targets(&expr)? {
                let stats = Figures::of(&shard);
                for _ in 0..meta.settings.number_of_replicas {
                    copies.push(copy(&meta, shard.number(), false, "UNASSIGNED", None, None));
                }
                copies.push(copy(
                    &meta,
                    shard.number(),
                    true,
                    "STARTED",
                    Some(here.clone()),
                    Some(stats),
                ));
            }
            Ok(copies)
        })
        .await?
    };
    // OpenSearch lists by index and shard, the primary before its replicas.
    copies.sort_by(|a, b| {
        (&a.meta.name, a.shard, !a.primary).cmp(&(&b.meta.name, b.shard, !b.primary))
    });
    let bytes = super::bytes(query);
    answer(
        query,
        "shards",
        &SHARDS,
        &copies,
        |copy, column| match column {
            "index" => Some(copy.meta.name.clone()),
            "shard" => Some(copy.shard.to_string()),
            "prirep" => Some(if copy.primary { "p" } else { "r" }.to_owned()),
            "state" => Some(copy.state.to_owned()),
            "docs" => copy.figures.map(|figures| figures.docs.to_string()),
            "store" => copy.figures.map(|figures| bytes(figures.bytes)),
            "ip" => copy.placed.as_ref().map(|placed| placed.ip.clone()),
            "node" => copy.placed.as_ref().map(|placed| placed.node.clone()),
            _ => None,
        },
    )
}

/// The shard copies of a cluster's indices that `expr` resolves to: each primary and replica where the cluster
/// state puts it, with the documents and size its node reports.
async fn cluster_copies(
    cluster: &Cluster,
    engine: Arc<Engine>,
    expr: &str,
) -> Result<Vec<ShardCopy>, Response> {
    let catalog = engine.catalog();
    let metas: Vec<IndexMeta> = catalog
        .resolve_for(expr, Level::MetadataRead)
        .map_err(|err| crate::error::OpenSearchError::from(err).into_response())?
        .iter()
        .filter_map(|name| catalog.get(name))
        .collect();
    let reported = crate::cluster::shards::gather(cluster, engine).await?;
    let state = cluster.state();
    let mut copies = Vec::new();
    for meta in metas {
        for number in 0..meta.settings.number_of_shards {
            // A moving copy is listed once, on its old node, as OpenSearch lists a relocating shard.
            let moving = state
                .copies(&meta.uuid, number)
                .and_then(|copies| copies.moving.as_ref())
                .and_then(|moving| Some((&moving.from, state.members.get(&moving.to)?)));
            let mut add = |primary: bool, shard_state: ShardState<'_>| {
                let (mut label, member) = match shard_state {
                    ShardState::Started(member) => ("STARTED", Some(member)),
                    ShardState::Initializing(member) => ("INITIALIZING", Some(member)),
                    ShardState::Unassigned => ("UNASSIGNED", None),
                };
                if member.is_some_and(|member| moving.is_some_and(|(_, to)| to.id == member.id)) {
                    return;
                }
                let placed = member.map(|member| {
                    let mut node = member.name.clone();
                    if let Some((_, to)) = moving.filter(|(from, _)| **from == member.id) {
                        label = "RELOCATING";
                        node = format!("{node} -> {} {} {}", host_of(&to.http), to.id, to.name);
                    }
                    Placed {
                        ip: host_of(&member.http),
                        node,
                    }
                });
                let figures = member.and_then(|member| {
                    reported
                        .get(&(meta.uuid.clone(), number, member.id.clone()))
                        .copied()
                });
                copies.push(copy(&meta, number, primary, label, placed, figures));
            };
            add(true, state.shard(&meta.uuid, number));
            let replicas = state.replicas(&meta.uuid, number);
            let missing = usize::try_from(meta.settings.number_of_replicas)
                .unwrap_or(0)
                .saturating_sub(replicas.len());
            for replica in replicas {
                add(false, replica);
            }
            for _ in 0..missing {
                add(false, ShardState::Unassigned);
            }
        }
    }
    Ok(copies)
}

fn copy(
    meta: &IndexMeta,
    shard: u32,
    primary: bool,
    state: &'static str,
    placed: Option<Placed>,
    figures: Option<Figures>,
) -> ShardCopy {
    ShardCopy {
        meta: meta.clone(),
        shard,
        primary,
        state,
        placed,
        figures,
    }
}
