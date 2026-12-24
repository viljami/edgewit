//! `GET /_cluster/state[/{metric}[/{index}]]`: the cluster's nodes, index metadata and shard routing, as OpenSearch
//! shows its cluster state.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-state/>

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_cluster::state::{ClusterState, Kind, ShardState};
use edgewit_core::{catalog::IndexMeta, engine::Engine, render};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    index_options::{Closed, available_or_none},
    node::Node,
    params,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters OpenSearch takes on `_cluster/state`.
const ACCEPTED: [&str; 11] = [
    "local",
    "cluster_manager_timeout",
    "master_timeout",
    "flat_settings",
    "wait_for_metadata_version",
    "wait_for_timeout",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
    "pretty",
    "human",
];

/// One shard copy as the routing table shows it.
struct Copy {
    index: String,
    uuid: String,
    shard: u32,
    kind: Kind,
    /// The id of the node holding it; none while unassigned.
    node: Option<String>,
    initializing: bool,
    /// Unassigned while the node that left with it is waited for (ADR 0051).
    delayed: bool,
}

impl Copy {
    fn render(&self) -> Value {
        let state = match (&self.node, self.initializing) {
            (None, _) => "UNASSIGNED",
            (Some(_), true) => "INITIALIZING",
            (Some(_), false) => "STARTED",
        };
        let mut out = json!({
            "state": state,
            "primary": self.kind == Kind::Primary,
            "searchOnly": self.kind == Kind::Search,
            "node": self.node,
            "relocating_node": null,
            "shard": self.shard,
            "index": self.index,
        });
        if let Some(node) = &self.node {
            out["allocation_id"] = json!({ "id": format!("{}-{}-{node}", self.uuid, self.shard) });
            return out;
        }
        let source = match self.kind {
            Kind::Search => "EMPTY_STORE",
            Kind::Primary | Kind::Replica => "PEER",
        };
        out["recovery_source"] = json!({ "type": source });
        out["unassigned_info"] = json!({
            "reason": if self.delayed { "NODE_LEFT" } else { "INDEX_CREATED" },
            "delayed": self.delayed,
            "allocation_status": "no_attempt",
        });
        out
    }
}

/// The copies of every shard of `meta`: the primary on this node, the others unassigned, as one node holds them.
fn local_copies(meta: &IndexMeta, node: &str) -> Vec<Copy> {
    let mut copies = Vec::new();
    for shard in 0..meta.settings.number_of_shards {
        copies.push(copy(
            meta,
            shard,
            Kind::Primary,
            Some(node.to_owned()),
            false,
        ));
        for _ in 0..meta.settings.number_of_replicas {
            copies.push(copy(meta, shard, Kind::Replica, None, false));
        }
        for _ in 0..meta.settings.number_of_search_replicas() {
            copies.push(copy(meta, shard, Kind::Search, None, false));
        }
    }
    copies
}

/// The copies of every shard of `meta` where the cluster state places them.
fn cluster_copies(meta: &IndexMeta, state: &ClusterState) -> Vec<Copy> {
    let mut copies = Vec::new();
    for shard in 0..meta.settings.number_of_shards {
        for listed in state.listed(&meta.uuid, shard) {
            let (node, initializing) = match listed.state {
                ShardState::Started(member) => (Some(member.id.clone()), false),
                ShardState::Initializing(member) => (Some(member.id.clone()), true),
                ShardState::Unassigned => (None, false),
            };
            // An allocated replica is unassigned only while its node is away and waited for (ADR 0051).
            let delayed = listed.allocated && listed.kind == Kind::Replica && node.is_none();
            copies.push(Copy {
                delayed,
                ..copy(meta, shard, listed.kind, node, initializing)
            });
        }
    }
    copies
}

fn copy(
    meta: &IndexMeta,
    shard: u32,
    kind: Kind,
    node: Option<String>,
    initializing: bool,
) -> Copy {
    Copy {
        index: meta.name.clone(),
        uuid: meta.uuid.clone(),
        shard,
        kind,
        node,
        initializing,
        delayed: false,
    }
}

/// An index's metadata as the cluster state shows it.
fn index_metadata(meta: &IndexMeta) -> Value {
    let rendered = render::index(meta);
    let shards = 0..meta.settings.number_of_shards;
    json!({
        "version": 1,
        "mapping_version": 1,
        "settings_version": 1,
        "aliases_version": 1,
        "routing_num_shards": meta.settings.placement().routing_shards,
        "state": if meta.closed { "close" } else { "open" },
        "settings": rendered["settings"],
        "mappings": { "_doc": rendered["mappings"] },
        "aliases": meta.aliases.keys().collect::<Vec<_>>(),
        "primary_terms": shards.clone().map(|shard| (shard.to_string(), json!(1))).collect::<Map<_, _>>(),
        "in_sync_allocations": shards.map(|shard| (shard.to_string(), json!([]))).collect::<Map<_, _>>(),
        "rollover_info": {},
        "system": false,
    })
}

/// The blocks of `metas`, by index and block id; an empty object without one.
fn blocks(metas: &[IndexMeta]) -> Value {
    let blocked: Map<String, Value> = metas
        .iter()
        .map(|meta| {
            let mut blocks: Map<String, Value> = meta.settings.block_states().collect();
            if meta.closed {
                let closed = json!({
                    "description": "index closed",
                    "retryable": false,
                    "levels": ["read", "write"],
                });
                blocks.insert("4".to_owned(), closed);
            }
            (meta.name.clone(), blocks)
        })
        .filter(|(_, blocks)| !blocks.is_empty())
        .map(|(name, blocks)| (name, blocks.into()))
        .collect();
    if blocked.is_empty() {
        return json!({});
    }
    json!({ "indices": blocked })
}

/// The cluster state as `metrics` select it (every part for `_all` or none), with the metadata and routing of the
/// indices `expr` names.
pub(crate) fn state(
    engine: &Engine,
    node: &Node,
    cluster: Option<&Cluster>,
    metrics: &[&str],
    expr: &str,
) -> Value {
    let wants = |metric: &str| {
        metrics
            .iter()
            .any(|wanted| *wanted == metric || *wanted == "_all")
    };
    let catalog = engine.catalog();
    let metas: Vec<IndexMeta> = catalog
        .resolve(expr)
        .unwrap_or_default()
        .iter()
        .filter_map(|name| catalog.get(name))
        .collect();
    let applied = cluster.map(Cluster::state);
    let manager = cluster.map_or_else(
        || Some(node.id.clone()),
        |cluster| cluster.manager().map(|member| member.id),
    );
    let cluster_uuid = applied.as_ref().map_or_else(
        || node.cluster_uuid.clone(),
        |state| state.cluster_uuid.clone(),
    );
    let mut out = json!({ "cluster_name": node.cluster_name, "cluster_uuid": cluster_uuid });
    if wants("version") {
        out["version"] = json!(applied.as_ref().map_or(1, |state| state.version));
        out["state_uuid"] = json!(format!(
            "{cluster_uuid}-{}",
            applied.as_ref().map_or(1, |state| state.version)
        ));
    }
    if wants("master_node") {
        out["master_node"] = json!(manager);
    }
    if wants("cluster_manager_node") {
        out["cluster_manager_node"] = json!(manager);
    }
    if wants("blocks") {
        out["blocks"] = blocks(&metas);
    }
    if wants("nodes") {
        out["nodes"] = nodes(node, applied.as_deref());
    }
    if wants("metadata") {
        out["metadata"] = metadata(engine, &cluster_uuid, manager.as_deref(), &metas);
        if let Some(gone) = node.decommission.get() {
            out["metadata"]["decommissionedAttribute"] = gone.shown();
        }
        if let Some(weights) = node.weighted.get().shown() {
            out["metadata"]["weighted_shard_routing"] = weights;
        }
    }
    let copies: Vec<Copy> = metas
        .iter()
        .flat_map(|meta| match &applied {
            Some(state) => cluster_copies(meta, state),
            None => local_copies(meta, &node.id),
        })
        .collect();
    if wants("routing_table") {
        let mut indices = Map::new();
        for copy in &copies {
            let shards = indices
                .entry(copy.index.clone())
                .or_insert_with(|| json!({ "shards": {} }));
            let list = shards["shards"]
                .as_object_mut()
                .expect("an object")
                .entry(copy.shard.to_string())
                .or_insert_with(|| json!([]));
            list.as_array_mut().expect("an array").push(copy.render());
        }
        out["routing_table"] = json!({ "indices": indices });
    }
    if wants("routing_nodes") {
        let mut by_node = Map::new();
        let mut unassigned = Vec::new();
        for copy in &copies {
            match &copy.node {
                Some(id) => by_node
                    .entry(id.clone())
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("an array")
                    .push(copy.render()),
                None => unassigned.push(copy.render()),
            }
        }
        out["routing_nodes"] = json!({ "unassigned": unassigned, "nodes": by_node });
    }
    out
}

/// The nodes: this one alone, else every live member of the cluster.
fn nodes(node: &Node, state: Option<&ClusterState>) -> Value {
    let Some(state) = state else {
        let address = format!("{}:9300", node.publish_address().ip());
        return json!({ node.id.clone(): {
            "name": node.name,
            "ephemeral_id": node.id,
            "transport_address": address,
            "attributes": node.attributes,
        }});
    };
    state
        .members
        .values()
        .filter(|member| state.live.contains(&member.id))
        .map(|member| {
            let entry = json!({
                "name": member.name,
                "ephemeral_id": member.id,
                "transport_address": member.transport,
                "attributes": member.attributes,
            });
            (member.id.clone(), entry)
        })
        .collect::<Map<_, _>>()
        .into()
}

/// The metadata part: coordination, the templates, and the indices `metas`.
fn metadata(
    engine: &Engine,
    cluster_uuid: &str,
    manager: Option<&str>,
    metas: &[IndexMeta],
) -> Value {
    let config: Vec<&str> = manager.into_iter().collect();
    let mut out = json!({
        "cluster_uuid": cluster_uuid,
        "cluster_uuid_committed": true,
        "cluster_coordination": {
            "term": 1,
            "last_committed_config": config,
            "last_accepted_config": config,
            "voting_config_exclusions": [],
        },
        "templates": legacy_templates(engine),
        "indices": metas
            .iter()
            .map(|meta| (meta.name.clone(), index_metadata(meta)))
            .collect::<Map<_, _>>(),
        "index-graveyard": { "tombstones": [] },
    });
    let templates = engine.templates().get(None).unwrap_or_default();
    if !templates.is_empty() {
        out["index_template"] = json!({ "index_template": templates
            .iter()
            .map(|(name, template)| (name.clone(), template.render()))
            .collect::<Map<_, _>>() });
    }
    let scripts = engine.scripts().all().unwrap_or_default();
    if !scripts.is_empty() {
        out["stored_scripts"] = scripts
            .into_iter()
            .map(|(id, script)| (id, json!(script)))
            .collect::<Map<_, _>>()
            .into();
    }
    let components = engine.component_templates().get(None).unwrap_or_default();
    if !components.is_empty() {
        out["component_template"] = json!({ "component_template": components
            .iter()
            .map(|(name, template)| (name.clone(), edgewit_core::template::component::render(template)))
            .collect::<Map<_, _>>() });
    }
    out
}

/// The legacy templates, with the type that OpenSearch names inside.
fn legacy_templates(engine: &Engine) -> Map<String, Value> {
    let templates = engine.legacy_templates().get(None).unwrap_or_default();
    templates
        .into_iter()
        .map(|(name, template)| {
            let mut shown = template.render(false);
            if shown["mappings"] != json!({}) {
                shown["mappings"] = json!({ "_doc": shown["mappings"] });
            }
            (name, shown)
        })
        .collect()
}

async fn answer(
    engine: Arc<Engine>,
    node: Arc<Node>,
    cluster: Option<Arc<Cluster>>,
    metrics: String,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &ACCEPTED)?;
    let state = tokio::task::spawn_blocking(move || {
        let metrics: Vec<&str> = metrics.split(',').collect();
        state(&engine, &node, cluster.as_deref(), &metrics, &expr)
    })
    .await
    .unwrap_or_default();
    Ok(Json(state).into_response())
}

/// Handles `GET /_cluster/state`: every part of the state.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(get, path = "/_cluster/state", responses((status = 200, description = "The cluster state.")))]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let every = edgewit_core::catalog::with_hidden("_all");
    answer(
        engine,
        node,
        cluster,
        "_all".to_owned(),
        every,
        &uri,
        &query,
    )
    .await
}

/// Handles `GET /_cluster/state/{metric}`: the parts `metric` lists (`version`, `master_node`,
/// `cluster_manager_node`, `blocks`, `nodes`, `metadata`, `routing_table`, `routing_nodes`, or `_all`).
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_cluster/state/{metric}",
    params(("metric" = String, Path, description = "The parts of the state, comma-separated.")),
    responses((status = 200, description = "The parts of the cluster state."))
)]
pub async fn metric(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(metric): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let every = edgewit_core::catalog::with_hidden("_all");
    answer(engine, node, cluster, metric, every, &uri, &query).await
}

/// Handles `GET /_cluster/state/{metric}/{index}`: the parts `metric` lists, for the indices `index` names.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_cluster/state/{metric}/{index}",
    params(
        ("metric" = String, Path, description = "The parts of the state, comma-separated."),
        ("index" = String, Path, description = "An index expression."),
    ),
    responses((status = 200, description = "The parts of the cluster state for those indices."))
)]
pub async fn metric_index(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path((metric, index)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &ACCEPTED)?;
    let index = crate::wildcards::open_by_default(&query, &index);
    let mut options = vec![("ignore_unavailable".to_owned(), "true".to_owned())];
    options.extend(query.iter().cloned());
    let index = available_or_none(engine.catalog(), &options, &index, Closed::Kept)?;
    answer(engine, node, cluster, metric, index, &uri, &query).await
}
