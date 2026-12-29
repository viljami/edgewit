//! `GET /_cat/health` and `GET /_cat/shards[/{index}]` for one node (ADR 0019).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-health/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-shards/>

use edgewit_core::settings::Level;
use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_cluster::state::{Kind, ShardState};
use edgewit_core::{
    catalog::{IndexMeta, with_hidden},
    engine::Engine,
};
use serde_json::Value;

use super::{
    columns::{HEALTH, SHARDS},
    epoch_and_time,
    limits::Table,
    table::Cell,
};
use crate::{
    cluster::{
        Cluster,
        shards::{self, Figures},
    },
    health::Health,
    indices::blocking,
    node::Node,
};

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
    if let Some(help) = HEALTH.check(&uri, &query, &[])? {
        return Ok(help);
    }
    let health = Health::current(engine, cluster.as_deref()).await?;
    let (epoch, timestamp) = epoch_and_time();
    HEALTH.answer(&query, &[health], |health, column| {
        Some(match column {
            "epoch" => Cell::Number(epoch),
            "timestamp" => timestamp.as_str().into(),
            "cluster" => node.cluster_name.as_str().into(),
            "status" => health.status.as_str().into(),
            "node.total" => Cell::Number(health.nodes),
            "node.data" => Cell::Number(health.data_nodes),
            "discovered_cluster_manager" => "true".into(),
            "shards" => Cell::Number(health.active),
            "pri" => Cell::Number(health.primaries),
            "init" => Cell::Number(health.initializing),
            "relo" => Cell::Number(health.relocating),
            "unassign" => Cell::Number(health.unassigned),
            "max_task_wait_time" => "-".into(),
            "active_shards_percent" => format!("{:.1}%", health.active_percent()).into(),
            _ => Cell::Number(0),
        })
    })
}

/// The host of a `host:port` address.
pub(crate) fn host_of(address: &str) -> String {
    address
        .rsplit_once(':')
        .map_or(address, |(host, _)| host)
        .trim_matches(['[', ']'])
        .to_owned()
}

/// One copy of a shard: what it is for, its state, its node when it has one, and its documents and size when
/// that node reports them.
#[derive(Clone)]
pub(super) struct ShardCopy {
    pub(super) meta: IndexMeta,
    pub(super) shard: u32,
    kind: Kind,
    state: &'static str,
    placed: Option<Placed>,
    figures: Option<Figures>,
    /// Its counters, when a column shows them.
    stats: Option<Value>,
}

impl ShardCopy {
    /// Why no node has it, as OpenSearch names it.
    fn reason(&self) -> &'static str {
        if self.meta.closed {
            "INDEX_CLOSED"
        } else {
            "INDEX_CREATED"
        }
    }

    /// Where it would come from.
    fn source(&self) -> &'static str {
        match self.kind {
            Kind::Primary => "existing_store",
            Kind::Replica => "peer",
            Kind::Search => "empty_store",
        }
    }
}

/// The node a shard copy is on.
#[derive(Clone)]
struct Placed {
    id: String,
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
    if let Some(help) = SHARDS.check(&uri, &query, &["local"])? {
        return Ok(help);
    }
    let every = with_hidden("_all");
    Table::Shards.check(&engine, &every)?;
    let metas = engine.catalog().list().into_iter();
    let closed: Vec<ShardCopy> = metas
        .filter(|meta| meta.closed)
        .flat_map(|meta| closed_copies(&meta))
        .collect();
    let mut copies = copies_of(engine, &node, cluster, every, SHARDS.counts(&query)).await?;
    copies.extend(closed);
    in_order(&mut copies);
    SHARDS.answer(&query, &copies, shard_cell)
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
    if let Some(help) = SHARDS.check(&uri, &query, &["local"])? {
        return Ok(help);
    }
    Table::Shards.check(&engine, &index)?;
    let copies = copies_of(engine, &node, cluster, index, SHARDS.counts(&query)).await?;
    SHARDS.answer(&query, &copies, shard_cell)
}

/// Orders `copies` as OpenSearch does: by index and shard, the primary before its replicas.
fn in_order(copies: &mut [ShardCopy]) {
    copies.sort_by(|a, b| (&a.meta.name, a.shard, a.kind).cmp(&(&b.meta.name, b.shard, b.kind)));
}

/// The shard copies of the open indices that `expr` resolves to, in OpenSearch's order.
pub(super) async fn copies_of(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: String,
    counts: bool,
) -> Result<Vec<ShardCopy>, Response> {
    let counted = if counts {
        shards::counters(cluster.as_deref(), Arc::clone(&engine), &node.id).await?
    } else {
        Vec::new()
    };
    let mut copies = if let Some(cluster) = cluster {
        cluster_copies(&cluster, engine, &expr).await?
    } else {
        let here = Placed {
            id: node.id.clone(),
            ip: node.publish_address().ip().to_string(),
            node: node.name.clone(),
        };
        blocking(move || {
            let mut copies = Vec::new();
            engine.catalog().resolve_for(&expr, Level::MetadataRead)?;
            for (meta, shard) in engine.targets(&expr)? {
                let stats = Figures::of(&shard);
                copies.extend(missing_replicas(&meta, shard.number()));
                copies.push(copy(
                    &meta,
                    shard.number(),
                    Kind::Primary,
                    "STARTED",
                    Some(here.clone()),
                    Some(stats),
                ));
            }
            Ok(copies)
        })
        .await?
    };
    let mut counted: HashMap<(String, u32, String), Value> = counted
        .into_iter()
        .map(|copy| ((copy.uuid, copy.shard, copy.node), copy.stats))
        .collect();
    for copy in &mut copies {
        if let Some(placed) = &copy.placed {
            let place = (copy.meta.uuid.clone(), copy.shard, placed.id.clone());
            copy.stats = counted.remove(&place);
        }
    }
    in_order(&mut copies);
    Ok(copies)
}

/// What `copy` shows in `column`.
pub(super) fn shard_cell(copy: &ShardCopy, column: &str) -> Option<Cell> {
    Some(match column {
        "index" => copy.meta.name.as_str().into(),
        "shard" => Cell::Number(copy.shard.into()),
        "prirep" => match copy.kind {
            Kind::Primary => "p",
            Kind::Replica => "r",
            Kind::Search => "s",
        }
        .into(),
        "state" => copy.state.into(),
        "docs" => Cell::Number(copy.figures?.docs),
        "store" => Cell::Bytes(copy.figures?.bytes),
        "ip" => copy.placed.as_ref()?.ip.as_str().into(),
        "id" => copy.placed.as_ref()?.id.as_str().into(),
        "node" => copy.placed.as_ref()?.node.as_str().into(),
        "docs.deleted" => Cell::Number(copy.figures?.deleted),
        "unassigned.reason" if copy.state == "UNASSIGNED" => copy.reason().into(),
        "recoverysource.type" if copy.state == "UNASSIGNED" => copy.source().into(),
        _ => return SHARDS.counted(column, copy.stats.as_ref()?),
    })
}

/// The shard copies of a cluster's indices that `expr` resolves to: each where the cluster state puts it, with the
/// documents and size its node reports.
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
            for listed in state.listed(&meta.uuid, number) {
                let (mut label, member) = match listed.state {
                    ShardState::Started(member) => ("STARTED", Some(member)),
                    ShardState::Initializing(member) => ("INITIALIZING", Some(member)),
                    ShardState::Unassigned => ("UNASSIGNED", None),
                };
                if member.is_some_and(|member| moving.is_some_and(|(_, to)| to.id == member.id)) {
                    continue;
                }
                let placed = member.map(|member| {
                    let mut node = member.name.clone();
                    if let Some((_, to)) = moving.filter(|(from, _)| **from == member.id) {
                        label = "RELOCATING";
                        node = format!("{node} -> {} {} {}", host_of(&to.http), to.id, to.name);
                    }
                    Placed {
                        id: member.id.clone(),
                        ip: host_of(&member.http),
                        node,
                    }
                });
                let figures = member.and_then(|member| {
                    reported
                        .get(&(meta.uuid.clone(), number, member.id.clone()))
                        .copied()
                });
                copies.push(copy(&meta, number, listed.kind, label, placed, figures));
            }
        }
    }
    Ok(copies)
}

/// The replicas of a shard of `meta`, which one node cannot assign.
fn missing_replicas(meta: &IndexMeta, shard: u32) -> impl Iterator<Item = ShardCopy> {
    let missing = move |kind, count: u32| {
        let missing = copy(meta, shard, kind, "UNASSIGNED", None, None);
        (0..count).map(move |_| missing.clone())
    };
    let settings = &meta.settings;
    let replicas = missing(Kind::Replica, settings.number_of_replicas);
    replicas.chain(missing(Kind::Search, settings.number_of_search_replicas()))
}

/// The copies of a closed index, which no node has open.
pub(super) fn closed_copies(meta: &IndexMeta) -> Vec<ShardCopy> {
    let shards = 0..meta.settings.number_of_shards;
    let copies = shards.flat_map(|shard| {
        let primary = copy(meta, shard, Kind::Primary, "UNASSIGNED", None, None);
        std::iter::once(primary).chain(missing_replicas(meta, shard))
    });
    copies.collect()
}

fn copy(
    meta: &IndexMeta,
    shard: u32,
    kind: Kind,
    state: &'static str,
    placed: Option<Placed>,
    figures: Option<Figures>,
) -> ShardCopy {
    ShardCopy {
        meta: meta.clone(),
        shard,
        kind,
        state,
        placed,
        figures,
        stats: None,
    }
}
