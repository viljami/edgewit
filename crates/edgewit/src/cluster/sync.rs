//! Keeping the node in step with the cluster state (ADR 0022). The manager changes metadata the way a single node
//! does, through its own catalog, and then publishes the metadata files as they are on its disk ([`publish`]).
//! Every node writes the files it receives, reloads its catalog, templates and cluster settings, removes the data of
//! deleted indices, and opens only the shards allocated to it ([`apply`]). The stored security files go the same way,
//! so users, roles, the audit configuration and API keys are the same on every node (ADR 0099).

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io,
    path::Path,
    sync::Arc,
};

use edgewit_cluster::{
    ClusterState, Command, Metadata,
    state::{
        IndexShards,
        balancing::Balancing,
        copying,
        diff::{self, MetadataDiff},
        disk::Thresholds,
        drain::{self, Drains},
        enable::{self, Enable, OfIndex},
        filter::Filters,
        limit::{self, PerNode},
        load,
        search::Wanted,
        transient::Transient,
    },
};
use edgewit_core::engine::Engine;
use edgewit_detector::definition::Purpose;

use super::Cluster;
use crate::node::Node;

/// The files under `data_dir` that hold the cluster's metadata.
pub const FILES: &[&str] = &[
    "catalog.json",
    "templates.json",
    edgewit_core::template::COMPONENT_FILE,
    edgewit_core::template::legacy::FILE,
    edgewit_core::scripts::FILE,
    "cluster_settings.json",
    "ism.json",
    "rollups.json",
    edgewit_core::sm::store::FILE,
    edgewit_core::snapshot::FILE,
    edgewit_core::ingest::store::FILE,
    edgewit_core::search_pipeline::store::FILE,
    edgewit_core::synonyms::FILE,
    edgewit_core::vector_models::FILE,
    crate::ccr::store::FILE,
    crate::ccr::rules::FILE,
    crate::forward::store::FILE,
    crate::notifications::store::FILE,
    crate::alerting::store::FILE,
    crate::ml::store::FILE,
    crate::ql::datasources::store::FILE,
    crate::flow::store::FILE,
    crate::transforms::store::FILE,
    crate::detectors::store::file(Purpose::Detect),
    crate::detectors::store::file(Purpose::Forecast),
    crate::relevance::schedules::FILE,
    crate::weighted::FILE,
    crate::decommission::FILE,
    crate::deployments::FILE,
    crate::workload::state::FILE,
];

/// The metadata files and the stored security files.
fn all_files() -> impl Iterator<Item = &'static &'static str> {
    FILES.iter().chain(crate::security::store::SHARED)
}

/// The metadata as it is on this node's disk.
///
/// # Errors
///
/// A file exists but cannot be read.
pub fn collect(engine: &Engine, node: &Node) -> io::Result<Metadata> {
    let mut files = BTreeMap::new();
    for name in all_files() {
        match edgewit_core::atomic_file::read_to_string(&node.data_dir.join(name)) {
            Ok(text) => {
                files.insert((*name).to_owned(), text);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    let indices = engine
        .catalog()
        .list()
        .into_iter()
        .map(|meta| {
            (
                meta.uuid.clone(),
                IndexShards {
                    name: meta.name,
                    shards: meta.settings.number_of_shards,
                    replicas: meta.settings.number_of_replicas,
                    delayed_ms: u64::try_from(meta.settings.delayed_timeout().as_millis())
                        .unwrap_or(u64::MAX),
                    filters: Filters::from_settings(
                        "",
                        meta.settings
                            .routing_allocation
                            .iter()
                            .map(|(key, value)| (key.as_str(), value.as_str())),
                    ),
                    per_node: PerNode(meta.settings.shards_per_node.unwrap_or(-1)),
                    enable: OfIndex::from_settings(
                        meta.settings.enabled.allocation.as_deref(),
                        meta.settings.enabled.rebalance.as_deref(),
                    ),
                    searchable: meta.settings.searchable.is_some(),
                    tier: crate::tiers::of(&meta.settings),
                    search: Wanted {
                        copies: meta.settings.number_of_search_replicas(),
                        only: meta.settings.blocks.is_search_only(),
                    },
                },
            )
        })
        .collect();
    let disk = Thresholds::from_settings(|name| node.settings.get(name));
    let cluster_filters = node
        .settings
        .starting_with(crate::cluster_settings::FILTERS);
    let filters = Filters::from_settings(
        crate::cluster_settings::FILTERS,
        cluster_filters
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
    Ok(Metadata {
        files,
        indices,
        disk,
        filters,
        awareness: crate::weighted::api::awareness(node),
        enable: Enable::from_settings(|name| node.settings.get(name)),
        per_node: node
            .settings
            .get(limit::CLUSTER)
            .and_then(|limit| limit.parse().ok())
            .map_or_else(PerNode::default, PerNode),
        balancing: Balancing::from_settings(|name| node.settings.get(name)),
        copying: copying::Limits::from_settings(|name| node.settings.get(name)),
        drains: node.deployments.drains(),
        transient: Transient::of(node.settings.transient()),
    })
}

/// Publishes this node's metadata when it differs from the cluster's; the manager calls it after every metadata
/// change. Returns the state version that holds it.
///
/// # Errors
///
/// The files cannot be read, or the cluster does not commit them; then the node's own metadata is put back to the
/// cluster's ([`restore`]). A cluster that holds none yet has nothing to put back: see [`before_first_change`].
pub async fn publish(cluster: &Cluster, engine: &Engine, node: &Node) -> Result<u64, String> {
    let mut metadata = collect(engine, node).map_err(|err| err.to_string())?;
    let state = cluster.state();
    // An older member would drop them, and miss them once upgraded.
    if !state.all_have(enable::SINCE) {
        metadata.enable = Enable::default();
        metadata.transient = Transient::default();
    }
    if !state.all_have(load::SINCE) {
        metadata.per_node = PerNode::default();
        for index in metadata.indices.values_mut() {
            index.per_node = PerNode::default();
        }
    }
    if !state.all_have(enable::SINCE_OF_INDEX) {
        for index in metadata.indices.values_mut() {
            index.enable = OfIndex::default();
        }
    }
    if !state.has_balancing() {
        metadata.balancing = Balancing::default();
    }
    if !state.all_have(copying::SINCE) {
        metadata.copying = copying::Limits::default();
    }
    if !state.all_have(drain::SINCE) {
        metadata.drains = Drains::default();
    }
    let diff = MetadataDiff::between(&state.metadata, &metadata);
    if diff.is_empty() {
        return Ok(state.version);
    }
    let mut searched = metadata.indices.values();
    if searched.any(|index| !index.search.is_none()) && !state.has_search_copies() {
        restore(cluster, engine, node, &state);
        return Err("a node of the cluster does not know copies that only search".to_owned());
    }
    let created = |uuid: &str| !state.metadata.indices.contains_key(uuid);
    let mut indices = engine.catalog().list().into_iter();
    if indices.any(|meta| meta.settings.remote_store.is_some() && created(&meta.uuid))
        && let Err(err) = crate::remote_store::members::check_all(&state, &cluster.local)
    {
        put_back(cluster, engine, node, &state);
        return Err(err);
    }
    // Only what changed, once every node can apply it (ADR 0062).
    let command = if state.all_run(diff::SINCE) {
        Command::MetadataDiff(diff)
    } else {
        Command::Metadata(metadata)
    };
    match cluster.propose(command).await {
        Ok(version) => {
            apply(cluster, engine, node, &cluster.state());
            Ok(version)
        }
        Err(err) => {
            put_back(cluster, engine, node, &cluster.state());
            Err(err)
        }
    }
}

/// [`restore`], unless the cluster holds no metadata yet: the files here may then be those the node brought along.
fn put_back(cluster: &Cluster, engine: &Engine, node: &Node, state: &ClusterState) {
    if !state.metadata.files.is_empty() {
        restore(cluster, engine, node, state);
    }
}

/// What to [`restore`] when the cluster does not commit its first change: its state with this node's metadata as it is
/// now, the files the node brought along included. `None` once the cluster holds metadata, which [`publish`] puts back.
///
/// # Errors
///
/// The metadata files cannot be read.
pub fn before_first_change(
    cluster: &Cluster,
    engine: &Engine,
    node: &Node,
) -> io::Result<Option<ClusterState>> {
    let state = cluster.state();
    if !state.metadata.files.is_empty() {
        return Ok(None);
    }
    let metadata = collect(engine, node)?;
    Ok(Some(ClusterState {
        metadata,
        ..(*state).clone()
    }))
}

/// Puts this node's metadata files back to what `state` holds, after a change the cluster did not commit.
pub fn restore(cluster: &Cluster, engine: &Engine, node: &Node, state: &ClusterState) {
    let written = write_files(&node.data_dir, &state.metadata);
    let removed = remove_uncommitted(&node.data_dir, &state.metadata);
    for changed in [written, removed] {
        match changed {
            Ok(changed) => reload_security(cluster, &changed),
            Err(err) => tracing::error!("cannot restore the cluster metadata: {err}"),
        }
    }
    reload(engine, node);
    follow_transient(node, state);
}

/// Puts the transient settings `state` holds in effect.
fn follow_transient(node: &Node, state: &ClusterState) {
    let transient = &state.metadata.transient;
    if transient.published {
        node.settings.set_transient(&transient.settings);
    }
}

/// Puts the stored security files in force when `changed` names one of them.
fn reload_security(cluster: &Cluster, changed: &[&str]) {
    if changed
        .iter()
        .any(|name| crate::security::store::SHARED.contains(name))
        && let Some(layer) = cluster.security.get()
    {
        layer.reload();
    }
}

/// Brings this node's catalog and shards to `state`.
pub fn apply(cluster: &Cluster, engine: &Engine, node: &Node, state: &ClusterState) {
    follow_transient(node, state);
    node.ml.limits.share(state.live_members().count());
    if !state.metadata.files.is_empty() {
        let before: BTreeSet<String> = engine
            .catalog()
            .list()
            .into_iter()
            .map(|meta| meta.uuid)
            .collect();
        match write_files(&node.data_dir, &state.metadata) {
            Ok(changed) if !changed.is_empty() => {
                reload(engine, node);
                reload_security(cluster, &changed);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!("cannot write the cluster metadata: {err}");
                return;
            }
        }
        let deleted: Vec<String> = before
            .into_iter()
            .filter(|uuid| !state.metadata.indices.contains_key(uuid))
            .collect();
        engine.forget_indices(&deleted);
    }
    let local: HashSet<(String, u32)> = state.shards_of(&cluster.local.id).into_iter().collect();
    let followed = state.replicas_of(&cluster.local.id).into_iter();
    let searched = state.search_copies_of(&cluster.local.id);
    engine.set_replica_shards(followed.chain(searched).collect());
    engine.close_replaced();
    engine.set_local_shards(Some(local));
    engine.set_reads_streams(state.all_have(super::ingestion::SINCE));
    // A copy the cluster moved elsewhere (a returning node whose primary another node took over) is stale here.
    for meta in engine.catalog().list() {
        for number in 0..meta.settings.number_of_shards {
            // One of a search-only index is in its repository.
            let elsewhere = meta.settings.blocks.is_search_only()
                || state.copies(&meta.uuid, number).is_some_and(|copies| {
                    copies
                        .primary
                        .as_ref()
                        .is_some_and(|node| *node != cluster.local.id)
                });
            if elsewhere
                && !engine.is_local(&meta.uuid, number)
                && !engine.is_replica(&meta.uuid, number)
            {
                engine.drop_copy(&meta, number);
            }
        }
    }
    cluster.mark_synced(state.version);
}

/// Writes the files of `metadata` whose content differs from the ones on disk, and names them. A metadata diff
/// rewrites JSON files compactly (ADR 0062), so the same JSON written another way is not a change. The security
/// files are written readable by this process's user only.
fn write_files(data_dir: &Path, metadata: &Metadata) -> io::Result<Vec<&'static str>> {
    let mut changed = Vec::new();
    for (name, text) in &metadata.files {
        let Some(known) = all_files().find(|known| **known == name.as_str()) else {
            continue;
        };
        let on_disk = edgewit_core::atomic_file::read_to_string(&data_dir.join(name)).ok();
        if on_disk.is_some_and(|disk| same(&disk, text)) {
            continue;
        }
        match name.split_once('/') {
            Some((dir, file)) => {
                crate::security::store::write_private(&data_dir.join(dir), file, text.as_bytes())?;
            }
            None => edgewit_core::atomic_file::write(data_dir, name, text.as_bytes())?,
        }
        changed.push(*known);
    }
    Ok(changed)
}

/// Removes the metadata files the cluster does not hold, such as the one its first template made, and names them.
fn remove_uncommitted(data_dir: &Path, metadata: &Metadata) -> io::Result<Vec<&'static str>> {
    let mut removed = Vec::new();
    for name in all_files().filter(|name| !metadata.files.contains_key(**name)) {
        match std::fs::remove_file(data_dir.join(name)) {
            Ok(()) => removed.push(*name),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(removed)
}

/// Whether two metadata files say the same: equal text, or equal JSON.
fn same(one: &str, other: &str) -> bool {
    one == other
        || matches!(
            (
                serde_json::from_str::<serde_json::Value>(one),
                serde_json::from_str::<serde_json::Value>(other),
            ),
            (Ok(one), Ok(other)) if one == other
        )
}

/// Reloads what the metadata files under `data_dir` hold.
pub(crate) fn reload(engine: &Engine, node: &Node) {
    if let Err(err) = engine.reload_metadata() {
        tracing::error!("cannot reload the catalog: {err}");
    }
    node.pipelines.reload();
    if let Err(err) = node.settings.reload() {
        tracing::error!("cannot reload the cluster settings: {err}");
    }
    if let Err(err) = node.weighted.reload() {
        tracing::error!("cannot reload the weights of the searches: {err}");
    }
    if let Err(err) = node.decommission.reload() {
        tracing::error!("cannot reload which zone is out of service: {err}");
    }
    if let Err(err) = node.deployments.reload() {
        tracing::error!("cannot reload the deployments: {err}");
    }
    if let Err(err) = node.workload.reload() {
        tracing::error!("cannot reload the workload groups: {err}");
    }
}

/// Whether a state of `version` is older than the one this node already reflects (`synced`), which [`publish`]
/// applies on its own: applying it again would put older metadata back.
fn is_stale(version: u64, synced: u64) -> bool {
    version < synced
}

/// Applies every new cluster state to this node, until the process ends.
pub async fn run(cluster: Arc<Cluster>, engine: Arc<Engine>, node: Arc<Node>) {
    let mut states = cluster.subscribe();
    loop {
        // Not while the manager is between changing its own metadata and publishing it: the older state would undo
        // the change on its disk. The state is read only once the lock is held: one read before could be older than
        // what [`publish`] applied meanwhile, and applying it would forget the index just created and remove its
        // files while a request opens them.
        let metadata = cluster.lock_metadata().await;
        let state = Arc::clone(&states.borrow_and_update());
        if is_stale(state.version, cluster.synced()) {
            drop(metadata);
            if states.changed().await.is_err() {
                return;
            }
            continue;
        }
        let (cluster_ref, engine_ref, node_ref) =
            (Arc::clone(&cluster), Arc::clone(&engine), Arc::clone(&node));
        let applied = tokio::task::spawn_blocking(move || {
            apply(&cluster_ref, &engine_ref, &node_ref, &state);
        })
        .await;
        drop(metadata);
        if let Err(failed) = applied {
            crate::shutdown::resume(failed).await;
        }
        if states.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
