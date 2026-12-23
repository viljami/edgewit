//! `GET /_recovery` and `GET /{index}/_recovery`: how each shard copy came to be where it is (ADR 0053). A primary
//! recovered from a store: an empty one when its index was created since this node started, its own otherwise. A
//! replica recovered from its primary, as a whole copy or as a catch-up of the operations it missed (ADR 0052).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/recovery/>

use edgewit_core::settings::Level;
use std::{sync::Arc, time::SystemTime};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::Member;
use edgewit_core::{catalog::IndexMeta, engine::Engine, settings::searchable::Searchable};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{Cluster, recovery::log::PeerRecovery},
    index_options::{Closed, available_or_none},
    indices::blocking,
    node::Node,
    params, render,
};

/// The parameters these routes accept.
const ALLOWED: &[&str] = &[
    "active_only",
    "detailed",
    "allow_no_indices",
    "expand_wildcards",
    "ignore_unavailable",
];

/// Where a copy recovered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// An index created since this node started: there was nothing to recover.
    EmptyStore,
    /// The copy's own files.
    ExistingStore,
    /// The index's repositories (ADR 0142).
    RemoteStore,
    /// The snapshot the index is searched from (ADR 0143).
    Snapshot(Searchable),
    /// Another node's copy: the record of that recovery.
    Peer(PeerRecovery),
}

/// One shard copy of an index, on `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub shard: u32,
    pub primary: bool,
    pub target: Member,
    pub source: Source,
    /// The node a peer recovery copied from, when it is still a member.
    pub from: Option<Member>,
    /// When the copy's recovery started and stopped, in milliseconds since the Unix epoch.
    pub start_ms: u64,
    pub stop_ms: u64,
}

impl Entry {
    /// The recovery is over: always for a store, for a peer once the copy is in sync.
    #[must_use]
    pub fn done(&self) -> bool {
        match &self.source {
            Source::Peer(peer) => peer.done,
            _ => true,
        }
    }

    /// Makes this primary one brought back from its repositories `at` that moment, when that was since the node
    /// `started`.
    fn restored(&mut self, at: Option<SystemTime>, started: u64) {
        let since = at.and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok());
        let at = since.map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX));
        if at >= started.max(1) {
            self.source = Source::RemoteStore;
            (self.start_ms, self.stop_ms) = (at, at);
        }
    }

    /// OpenSearch's stage: a whole copy is in INDEX, a catch-up replays operations in TRANSLOG.
    #[must_use]
    pub fn stage(&self) -> &'static str {
        match &self.source {
            _ if self.done() => "DONE",
            Source::Peer(peer) if peer.catch_up => "TRANSLOG",
            _ => "INDEX",
        }
    }
}

/// Handles `GET /_recovery`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_recovery",
    responses((status = 200, description = "How each shard copy recovered.", content_type = "application/json"))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /{index}/_recovery`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value, a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_recovery",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "How each shard copy recovered.", content_type = "application/json"))
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, index, &uri, &query).await
}

async fn answer(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, ALLOWED)?;
    let pretty = render::is_pretty(query)?;
    let active_only = params::boolean(query, "active_only")?.unwrap_or(false);
    params::boolean(query, "detailed")?;
    let expr = available_or_none(engine.catalog(), query, &expr, Closed::LeftOut)?;
    let mut body = Map::new();
    for (meta, entries) in recoveries(engine, node, cluster, expr, active_only).await? {
        if !entries.is_empty() {
            let shards: Vec<Value> = entries.iter().map(render_entry).collect();
            body.insert(meta.name, json!({ "shards": shards }));
        }
    }
    Ok(render::json(&Value::Object(body), pretty))
}

/// Each open index `expr` resolves to, with how its copies recovered: all of them, or those that still do with
/// `active_only`.
pub(crate) async fn recoveries(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: String,
    active_only: bool,
) -> Result<Vec<(IndexMeta, Vec<Entry>)>, Response> {
    let own = Arc::clone(&engine);
    let indices = blocking(move || {
        let catalog = own.catalog();
        Ok(catalog
            .resolve_for(&expr, Level::MetadataRead)?
            .iter()
            .filter_map(|name| catalog.get(name))
            .filter(|meta| !meta.closed)
            .collect::<Vec<_>>())
    })
    .await?;
    let peers = match &cluster {
        Some(cluster) => crate::cluster::recovery::log::gather(cluster).await,
        None => Vec::new(),
    };
    let of = |meta: IndexMeta| {
        let mut entries = if let Some(cluster) = &cluster {
            in_cluster(&meta, &cluster.state(), &peers, node.started)
        } else {
            let mut entries = alone(&meta, &local(node), node.started);
            for entry in &mut entries {
                let at = engine.restored_at(&meta, entry.shard);
                entry.restored(at, node.started);
            }
            entries
        };
        entries.retain(|entry| !active_only || !entry.done());
        (meta, entries)
    };
    Ok(indices.into_iter().map(of).collect())
}

/// This node as a member, for a node outside a cluster.
pub(crate) fn local(node: &Node) -> Member {
    let address = node.publish_address().to_string();
    Member {
        id: node.id.clone(),
        name: node.name.clone(),
        raft_id: 0,
        transport: address.clone(),
        http: address,
        roles: node.roles.clone(),
        attributes: node.attributes.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

/// The store a primary recovered from, by when its index was created.
fn store(meta: &IndexMeta, started: u64) -> Source {
    if let Some(of) = &meta.settings.searchable {
        Source::Snapshot(of.clone())
    } else if meta.creation_date >= started {
        Source::EmptyStore
    } else {
        Source::ExistingStore
    }
}

/// The primaries of `meta` on a node outside a cluster, `target`, which holds all of them.
#[must_use]
pub fn alone(meta: &IndexMeta, target: &Member, started: u64) -> Vec<Entry> {
    let at = meta.creation_date.max(started);
    (0..meta.settings.number_of_shards)
        .map(|shard| Entry {
            shard,
            primary: true,
            target: target.clone(),
            source: store(meta, started),
            from: None,
            start_ms: at,
            stop_ms: at,
        })
        .collect()
}

/// Every assigned copy of `meta` in `state`: a copy with a record in `peers` recovered from its peer, a primary
/// or a search copy without one from its store, and a replica without one (its node restarted since) from its primary, at once.
#[must_use]
pub fn in_cluster(
    meta: &IndexMeta,
    state: &edgewit_cluster::ClusterState,
    peers: &[PeerRecovery],
    started: u64,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    for shard in 0..meta.settings.number_of_shards {
        let Some(copies) = state.copies(&meta.uuid, shard) else {
            continue;
        };
        let primary = copies.primary.iter().map(|id| (id, true));
        let others = copies.holders().skip(copies.primary.iter().count());
        for (id, is_primary) in primary.chain(others.map(|id| (id, false))) {
            let searches = copies.search.nodes.contains(id);
            let Some(target) = state.members.get(id) else {
                continue;
            };
            let peer = peers
                .iter()
                .find(|peer| peer.uuid == meta.uuid && peer.shard == shard && &peer.target == id);
            let at = meta.creation_date.max(started);
            let (source, start_ms, stop_ms) = match (peer, &copies.primary) {
                (Some(peer), _) => (Source::Peer(peer.clone()), peer.start_ms, peer.stop_ms),
                (None, _) if is_primary && copies.restored == Some(copies.term) => {
                    (Source::RemoteStore, at, at)
                }
                (None, _) if is_primary || searches => (store(meta, started), at, at),
                (None, Some(from)) => (Source::Peer(at_once(meta, shard, from, id)), at, at),
                (None, None) => continue,
            };
            let from = match &source {
                Source::Peer(peer) => state.members.get(&peer.source).cloned(),
                _ => None,
            };
            entries.push(Entry {
                shard,
                primary: is_primary,
                target: target.clone(),
                source,
                from,
                start_ms,
                stop_ms,
            });
        }
    }
    entries
}

/// A finished recovery of a copy on `target` from `source` that this node has no record of.
fn at_once(meta: &IndexMeta, shard: u32, source: &str, target: &str) -> PeerRecovery {
    PeerRecovery {
        uuid: meta.uuid.clone(),
        shard,
        source: source.to_owned(),
        target: target.to_owned(),
        catch_up: false,
        start_ms: 0,
        stop_ms: 0,
        ops: 0,
        bytes: 0,
        done: true,
    }
}

/// A member as OpenSearch describes a recovery's source or target node.
fn describe(member: &Member) -> Value {
    let host = member
        .transport
        .rsplit_once(':')
        .map_or(member.transport.as_str(), |(host, _)| host);
    json!({
        "id": member.id,
        "host": host,
        "transport_address": member.transport,
        "ip": host,
        "name": member.name,
    })
}

/// A percentage as OpenSearch writes it: `100.0%` when there was nothing to recover.
pub(crate) fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return "100.0%".to_owned();
    }
    let tenths = part.saturating_mul(1000) / total;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// One copy in OpenSearch's shape. A catch-up replays operations, as OpenSearch's translog phase does; a whole copy
/// counts its bytes as index bytes, as OpenSearch's file phase does.
#[must_use]
pub fn render_entry(entry: &Entry) -> Value {
    let (kind, ops, bytes) = match &entry.source {
        Source::EmptyStore => ("EMPTY_STORE", 0, 0),
        Source::ExistingStore => ("EXISTING_STORE", 0, 0),
        Source::RemoteStore => ("REMOTE_STORE", 0, 0),
        Source::Snapshot(_) => ("SNAPSHOT", 0, 0),
        Source::Peer(peer) if peer.catch_up => ("PEER", peer.ops, 0),
        Source::Peer(peer) => ("PEER", 0, peer.bytes),
    };
    let source = match (&entry.source, &entry.from) {
        (_, Some(from)) => describe(from),
        (Source::Peer(peer), None) => json!({ "id": peer.source }),
        (Source::Snapshot(of), None) => json!({
            "repository": of.repository,
            "snapshot": of.snapshot,
            "index": of.index,
            "isSearchableSnapshot": true,
        }),
        _ => json!({}),
    };
    let total_time = entry.stop_ms.saturating_sub(entry.start_ms);
    json!({
        "id": entry.shard,
        "type": kind,
        "stage": entry.stage(),
        "primary": entry.primary,
        "start_time_in_millis": entry.start_ms,
        "stop_time_in_millis": entry.stop_ms,
        "total_time_in_millis": total_time,
        "source": source,
        "target": describe(&entry.target),
        "index": {
            "size": {
                "total_in_bytes": bytes,
                "reused_in_bytes": 0,
                "recovered_in_bytes": bytes,
                "percent": percent(bytes, bytes),
            },
            "files": { "total": 0, "reused": 0, "recovered": 0, "percent": "0.0%" },
            "total_time_in_millis": total_time,
            "source_throttle_time_in_millis": 0,
            "target_throttle_time_in_millis": 0,
        },
        "translog": {
            "recovered": ops,
            "total": ops,
            "percent": percent(ops, ops),
            "total_on_start": ops,
            "total_time_in_millis": total_time,
        },
        "verify_index": { "check_index_time_in_millis": 0, "total_time_in_millis": 0 },
    })
}

#[cfg(test)]
mod tests;
