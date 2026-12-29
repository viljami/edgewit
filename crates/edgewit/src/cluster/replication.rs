//! Replicas (ADR 0022). A primary sends the WAL records of each write to every replica of its shard before the write
//! is acknowledged ([`Replicas`]); a replica that cannot take them is reported stale to the cluster manager first,
//! so only replicas holding every acknowledged write may take over. A new or returning replica is copied from its
//! primary ([`run`]), and then reported in sync.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{
    Command,
    state::{Copies, CopyOf},
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    shard::{Repair, replica::Replicator},
    wal::Record,
};
use serde::{Deserialize, Serialize};

use super::{
    Cluster,
    recovery::{limits, queue::Queue},
    route::Context,
};

pub mod resume;

/// The transport path of a primary's writes.
pub const REPLICATE: &str = "/_cluster_internal/replicate";
/// The transport path of a primary's forced refresh, for its replicas.
pub const REFRESH: &str = "/_cluster_internal/refresh";
/// The transport path a node asks the cluster manager to record a replica's state on.
pub const PROPOSE: &str = "/_cluster_internal/propose";

/// How long a replica may take to apply a write.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a replica may take to refresh.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

/// A primary's records for one shard.
#[derive(Debug, Serialize, Deserialize)]
pub struct Records {
    pub uuid: String,
    pub shard: u32,
    pub term: u64,
    /// The node id of the primary that sends them.
    pub primary: String,
    /// The cluster state version the primary had applied; the replica waits for it.
    pub state_version: u64,
    pub records: Vec<Record>,
    /// For a whole copy: the next `_seq_no` of the primary.
    pub next_seq_no: Option<u64>,
    /// For a part of a recovery: which one (ADR 0052). An older release sends none and ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<Repair>,
    /// For a recovery of a large shard: its primary waits while the replica's node takes enough others (ADR 0468).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
    /// For a later round of a recovery, which counts with those before it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

/// [`Records`] as a primary sends them, without a copy of the documents.
#[derive(Serialize)]
struct Sent<'a> {
    uuid: &'a str,
    shard: u32,
    term: u64,
    primary: &'a str,
    state_version: u64,
    records: &'a [Record],
    next_seq_no: Option<u64>,
}

/// A shard of an index, by the index's uuid.
#[derive(Debug, Serialize, Deserialize)]
pub struct ShardOf {
    pub uuid: String,
    pub shard: u32,
}

/// The cluster's [`Replicator`]: sends a primary's writes to the replicas of its shard.
#[derive(Debug)]
pub struct Replicas {
    pub cluster: Arc<Cluster>,
}

impl Replicator for Replicas {
    fn replicate(&self, uuid: &str, shard: u32, records: &[Record]) -> Result<u64, IndexError> {
        let cluster = &self.cluster;
        let state = cluster.state();
        let Some(copies) = state.copies(uuid, shard) else {
            return Ok(0);
        };
        if copies.primary.as_deref() != Some(cluster.local.id.as_str()) {
            return Err(not_primary(uuid, shard));
        }
        let message = Sent {
            uuid,
            shard,
            term: copies.term,
            primary: &cluster.local.id,
            state_version: cluster.synced(),
            records,
            next_seq_no: None,
        };
        // A replica whose node is away is waited for (ADR 0051), not written to: it is caught up when it returns.
        let sends = copies.replicas.iter().filter_map(|node| {
            let is_behind = !copies.in_sync.contains(node);
            if is_behind && cluster.recoveries.sending.has(uuid, shard, node) {
                return None;
            }
            let member = state
                .live_members()
                .find(|member| member.id == *node)?
                .clone();
            let message = &message;
            Some(async move {
                let sent = cluster.client.post_json::<_, u64>(
                    &member.transport,
                    REPLICATE,
                    message,
                    WRITE_TIMEOUT,
                );
                let sent = cluster.unless_cut_off(cluster.unless_gone(&member.id, sent));
                let sent = sent.await;
                (member.id, sent)
            })
        });
        let answers = block_on(futures_util::future::join_all(sends));
        let mut applied = 0;
        for (node, sent) in answers {
            match sent {
                Ok(_) => applied += 1,
                Err(err) if copies.in_sync.contains(&node) => {
                    tracing::warn!(
                        "replica of [{uuid}][{shard}] on [{node}] missed a write: {}",
                        err.message
                    );
                    mark_stale(cluster, copies, uuid, shard, &node)
                        .inspect_err(|_| cluster.compared.forget(uuid, shard))?;
                }
                Err(_) => {}
            }
        }
        Ok(applied)
    }

    fn refresh(&self, uuid: &str, shard: u32) {
        let cluster = &self.cluster;
        let state = cluster.state();
        let Some(copies) = state.copies(uuid, shard) else {
            return;
        };
        if copies.primary.as_deref() != Some(cluster.local.id.as_str()) {
            return;
        }
        let message = ShardOf {
            uuid: uuid.to_owned(),
            shard,
        };
        let sends = copies
            .replicas
            .iter()
            .filter(|node| state.live.contains(*node))
            .filter_map(|node| state.members.get(node))
            .map(|member| {
                let refreshed = cluster.client.post_json::<_, ()>(
                    &member.transport,
                    REFRESH,
                    &message,
                    REFRESH_TIMEOUT,
                );
                cluster.unless_cut_off(cluster.unless_gone(&member.id, refreshed))
            });
        for refreshed in block_on(futures_util::future::join_all(sends)) {
            if let Err(err) = refreshed {
                tracing::debug!(
                    "a replica of [{uuid}][{shard}] did not refresh: {}",
                    err.message
                );
            }
        }
    }

    fn published(&self, uuid: &str, shard: u32) {
        super::segments::published(&self.cluster, uuid, shard);
    }

    fn active_copies(&self, uuid: &str, shard: u32) -> u64 {
        let state = self.cluster.state();
        state.copies(uuid, shard).map_or(0, |copies| {
            let active = |node: &String| state.live.contains(node);
            let primary = copies.primary.iter().filter(|node| active(node)).count();
            let replicas = copies
                .in_sync
                .iter()
                .filter(|node| copies.replicas.contains(node) && active(node))
                .count();
            u64::try_from(primary + replicas).unwrap_or(u64::MAX)
        })
    }
}

/// Takes the replica on `node` out of sync before the write is acknowledged; the write fails when that cannot be
/// recorded or this node is no longer the primary.
fn mark_stale(
    cluster: &Arc<Cluster>,
    copies: &Copies,
    uuid: &str,
    shard: u32,
    node: &str,
) -> Result<(), IndexError> {
    let command = Command::Stale(CopyOf {
        uuid: uuid.to_owned(),
        shard,
        node: node.to_owned(),
        term: copies.term,
    });
    let unavailable = |reason: String| IndexError {
        reason: format!(
            "[{uuid}][{shard}] a replica missed the write and could not be marked stale: {reason}"
        ),
        ..IndexError::shard_unavailable(uuid, shard)
    };
    let version =
        block_on(cluster.unless_cut_off(cluster.propose_anywhere(command))).map_err(unavailable)?;
    if !block_on(cluster.wait_synced(version)) {
        return Err(unavailable("the cluster state did not arrive".to_owned()));
    }
    let state = cluster.state();
    match state.copies(uuid, shard) {
        Some(now) if now.term == copies.term && !now.in_sync.contains(node) => Ok(()),
        _ => Err(not_primary(uuid, shard)),
    }
}

pub(super) fn not_primary(uuid: &str, shard: u32) -> IndexError {
    IndexError {
        reason: format!("[{uuid}][{shard}] this node no longer holds the primary"),
        ..IndexError::shard_unavailable(uuid, shard)
    }
}

/// Runs `future` to its end from code that may not await: a blocking thread or a runtime worker.
pub(super) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let handle = tokio::runtime::Handle::current();
    tokio::task::block_in_place(|| handle.block_on(future))
}

/// Whether `message` comes from the current primary of its shard, and this node holds a replica of it.
pub(super) async fn check(cluster: &Cluster, message: &Records) -> Result<(), Response> {
    if !cluster.wait_synced(message.state_version).await {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "behind the cluster state").into_response());
    }
    let state = cluster.state();
    let ok = state
        .copies(&message.uuid, message.shard)
        .is_some_and(|copies| is_current(copies, message, &cluster.local.id));
    if ok {
        Ok(())
    } else {
        Err((
            StatusCode::CONFLICT,
            "not the current primary of a replica here",
        )
            .into_response())
    }
}

/// Whether the primary that sent `message` still holds its shard's term, and node `local` one of its replicas. A
/// node that lost the primary and got it back sends the same name under a later term.
fn is_current(copies: &Copies, message: &Records, local: &str) -> bool {
    copies.term == message.term
        && copies.primary.as_deref() == Some(message.primary.as_str())
        && copies.replicas.iter().any(|node| node == local)
}

/// The transport endpoint of a primary's writes: applies them to this node's replica.
pub async fn replicate(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let engine = Arc::clone(&context.engine);
    let applied = tokio::task::spawn_blocking(move || {
        engine.apply_replicated(&message.uuid, message.shard, &message.records, message.term)
    })
    .await;
    match applied {
        Ok(Ok(next)) => Json(next).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint of a primary's refresh: refreshes this node's replica, or copies the primary's new
/// segments to a replica that follows them (ADR 0100), or the repository's to a copy that only searches (ADR 0144).
pub async fn refresh(
    State(context): State<Arc<Context>>,
    Json(message): Json<ShardOf>,
) -> Response {
    let (cluster, engine) = (Arc::clone(&context.cluster), Arc::clone(&context.engine));
    let refreshed = tokio::task::spawn_blocking(move || {
        let (uuid, shard) = (message.uuid.as_str(), message.shard);
        if super::search_copies::holds(&cluster, uuid, shard) {
            super::search_copies::follow(&cluster, &engine, uuid, shard)
        } else if engine.follows(uuid, shard) {
            super::segments::follow(&cluster, &engine, uuid, shard)
        } else {
            engine.refresh_copy(uuid, shard).map_err(|err| err.reason)
        }
    })
    .await;
    match refreshed {
        Ok(Ok(())) => Json(()).into_response(),
        Ok(Err(reason)) => (StatusCode::SERVICE_UNAVAILABLE, reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint on the cluster manager: records a replica in sync or stale, or removes a node.
pub async fn propose(
    State(context): State<Arc<Context>>,
    Json(command): Json<Command>,
) -> Response {
    if !matches!(command, Command::InSync(_) | Command::Stale(_)) {
        return (
            StatusCode::BAD_REQUEST,
            "not a command other nodes may propose",
        )
            .into_response();
    }
    match context.cluster.propose(command).await {
        Ok(version) => Json(version).into_response(),
        Err(reason) => (StatusCode::SERVICE_UNAVAILABLE, reason).into_response(),
    }
}

/// Compares each primary on this node with its in-sync replicas when it may have ended ahead of them ([`resume`]), and
/// copies it to those that are not in sync, a few large ones at a time ([`Queue`]), on every state change, until the process ends.
pub async fn run(cluster: Arc<Cluster>, engine: Arc<Engine>) {
    let queue: Arc<Queue> = Arc::default();
    let mut states = cluster.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            changed = states.changed() => if changed.is_err() { return },
            _ = tick.tick() => {}
            () = queue.freed() => {}
        }
        let state = cluster.state();
        if cluster.synced() < state.version {
            continue;
        }
        for (uuid, shard) in state.shards_of(&cluster.local.id) {
            let Some(copies) = state.copies(&uuid, shard) else {
                continue;
            };
            // The primary's own name stands for the comparison with those in sync.
            let compared = cluster.compared.holds(&uuid, shard, copies.term);
            let own = (!compared && !copies.in_sync.is_empty()).then_some(&cluster.local.id);
            let behind = copies
                .replicas
                .iter()
                .filter(|node| !copies.in_sync.contains(*node) && state.live.contains(*node));
            for node in own.into_iter().chain(behind) {
                let key = (uuid.clone(), shard, node.clone());
                let is_own = *node == cluster.local.id;
                let is_large = !is_own && super::recovery::is_large(&engine, &uuid, shard);
                if !queue.start(
                    &key,
                    is_large,
                    limits::copies(&cluster.settings, limits::SENT),
                ) {
                    continue;
                }
                let (cluster, engine, queue) = (
                    Arc::clone(&cluster),
                    Arc::clone(&engine),
                    Arc::clone(&queue),
                );
                tokio::task::spawn_blocking(move || {
                    let done = if is_own {
                        resume::compare(&cluster, &engine, &key.0, key.1)
                    } else {
                        super::recovery::copy_to(&cluster, &engine, &key.0, key.1, &key.2, is_large)
                    };
                    let has_no_room =
                        matches!(&done, Err(err) if err.reason.contains(limits::BUSY));
                    if let Err(err) = done {
                        tracing::info!(
                            "copying [{}][{}] to [{}]: {}",
                            key.0,
                            key.1,
                            key.2,
                            err.reason
                        );
                    }
                    queue.end(&key, has_no_room);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
