//! Replicas (ADR 0022). A primary sends the WAL records of each write to every replica of its shard before the write
//! is acknowledged ([`Replicas`]); a replica that cannot take them is reported stale to the cluster manager first,
//! so only replicas holding every acknowledged write may take over. A new or returning replica is copied from its
//! primary while writes to that shard wait ([`run`]), and then reported in sync.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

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
use edgewit_core::{engine::Engine, error::IndexError, shard::replica::Replicator, wal::Record};
use serde::{Deserialize, Serialize};

use super::{Cluster, route::Context};

/// The transport path of a primary's writes.
pub const REPLICATE: &str = "/_cluster_internal/replicate";
/// The transport path of a whole copy of a shard.
pub const RECOVER: &str = "/_cluster_internal/recover";
/// The transport path of a primary's forced refresh, for its replicas.
pub const REFRESH: &str = "/_cluster_internal/refresh";
/// The transport path a node asks the cluster manager to record a replica's state on.
pub const PROPOSE: &str = "/_cluster_internal/propose";

/// How long a replica may take to apply a write.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a replica may take to refresh.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a replica may take to take a whole copy.
const RECOVER_TIMEOUT: Duration = Duration::from_secs(600);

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
        let message = Records {
            uuid: uuid.to_owned(),
            shard,
            term: copies.term,
            primary: cluster.local.id.clone(),
            state_version: cluster.synced(),
            records: records.to_vec(),
            next_seq_no: None,
        };
        let sends = copies.replicas.iter().filter_map(|node| {
            let member = state.members.get(node)?.clone();
            let message = &message;
            Some(async move {
                let sent = cluster
                    .client
                    .post_json::<_, u64>(&member.transport, REPLICATE, message, WRITE_TIMEOUT)
                    .await;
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
                    mark_stale(cluster, copies, uuid, shard, &node)?;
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
                cluster.client.post_json::<_, ()>(
                    &member.transport,
                    REFRESH,
                    &message,
                    REFRESH_TIMEOUT,
                )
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
    let version = block_on(cluster.propose_anywhere(command)).map_err(unavailable)?;
    if !block_on(cluster.wait_synced(version)) {
        return Err(unavailable("the cluster state did not arrive".to_owned()));
    }
    let state = cluster.state();
    match state.copies(uuid, shard) {
        Some(now) if now.term == copies.term && !now.in_sync.contains(node) => Ok(()),
        _ => Err(not_primary(uuid, shard)),
    }
}

fn not_primary(uuid: &str, shard: u32) -> IndexError {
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
async fn check(cluster: &Cluster, message: &Records) -> Result<(), Response> {
    if !cluster.wait_synced(message.state_version).await {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "behind the cluster state").into_response());
    }
    let state = cluster.state();
    let ok = state
        .copies(&message.uuid, message.shard)
        .is_some_and(|copies| {
            copies.term == message.term
                && copies.primary.as_deref() == Some(message.primary.as_str())
                && copies.replicas.contains(&cluster.local.id)
        });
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
        engine.apply_replicated(&message.uuid, message.shard, &message.records)
    })
    .await;
    match applied {
        Ok(Ok(next)) => Json(next).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint of a primary's forced refresh: refreshes this node's replica.
pub async fn refresh(
    State(context): State<Arc<Context>>,
    Json(message): Json<ShardOf>,
) -> Response {
    let engine = Arc::clone(&context.engine);
    let refreshed =
        tokio::task::spawn_blocking(move || engine.refresh_copy(&message.uuid, message.shard))
            .await;
    match refreshed {
        Ok(Ok(())) => Json(()).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint of a whole copy: replaces this node's replica with it.
pub async fn recover(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let engine = Arc::clone(&context.engine);
    let next = message.next_seq_no.unwrap_or_default();
    let restored = tokio::task::spawn_blocking(move || {
        engine.restore_replica(&message.uuid, message.shard, &message.records, next)
    })
    .await;
    match restored {
        Ok(Ok(())) => Json(next).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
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

/// Copies each primary on this node to its replicas that are not in sync, one shard at a time each, on every state
/// change, until the process ends.
pub async fn run(cluster: Arc<Cluster>, engine: Arc<Engine>) {
    let running: Arc<Mutex<HashSet<(String, u32, String)>>> = Arc::default();
    let mut states = cluster.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            changed = states.changed() => if changed.is_err() { return },
            _ = tick.tick() => {}
        }
        let state = cluster.state();
        if cluster.synced() < state.version {
            continue;
        }
        for (uuid, shard) in state.shards_of(&cluster.local.id) {
            let Some(copies) = state.copies(&uuid, shard) else {
                continue;
            };
            for node in copies
                .replicas
                .iter()
                .filter(|node| !copies.in_sync.contains(*node))
            {
                let key = (uuid.clone(), shard, node.clone());
                if !lock(&running).insert(key.clone()) {
                    continue;
                }
                let (cluster, engine, running) = (
                    Arc::clone(&cluster),
                    Arc::clone(&engine),
                    Arc::clone(&running),
                );
                tokio::task::spawn_blocking(move || {
                    if let Err(err) = copy_to(&cluster, &engine, &key.0, key.1, &key.2) {
                        tracing::info!(
                            "copying [{}][{}] to [{}]: {}",
                            key.0,
                            key.1,
                            key.2,
                            err.reason
                        );
                    }
                    lock(&running).remove(&key);
                });
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Copies this node's primary of shard `shard` of `uuid` to the replica on `node` and reports it in sync, while no
/// write reaches the shard.
fn copy_to(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
    node: &str,
) -> Result<(), IndexError> {
    let failed = |reason: String| IndexError {
        reason,
        ..IndexError::shard_unavailable(uuid, shard)
    };
    engine.with_snapshot(uuid, shard, |records, next_seq_no| {
        let state = cluster.state();
        let copies = state
            .copies(uuid, shard)
            .ok_or_else(|| not_primary(uuid, shard))?;
        let member = state
            .members
            .get(node)
            .ok_or_else(|| failed(format!("no node [{node}]")))?;
        if copies.primary.as_deref() != Some(cluster.local.id.as_str())
            || !copies.replicas.iter().any(|n| n == node)
        {
            return Err(not_primary(uuid, shard));
        }
        let message = Records {
            uuid: uuid.to_owned(),
            shard,
            term: copies.term,
            primary: cluster.local.id.clone(),
            state_version: cluster.synced(),
            records: records.to_vec(),
            next_seq_no: Some(next_seq_no),
        };
        block_on(cluster.client.post_json::<_, u64>(
            &member.transport,
            RECOVER,
            &message,
            RECOVER_TIMEOUT,
        ))
        .map_err(|err| failed(err.message))?;
        let command = Command::InSync(CopyOf {
            uuid: uuid.to_owned(),
            shard,
            node: node.to_owned(),
            term: copies.term,
        });
        let version = block_on(cluster.propose_anywhere(command)).map_err(failed)?;
        // Writes wait until this node holds the state with the replica in sync, so none skips it.
        if block_on(cluster.wait_synced(version)) {
            Ok(())
        } else {
            Err(failed("the cluster state did not arrive".to_owned()))
        }
    })
}
