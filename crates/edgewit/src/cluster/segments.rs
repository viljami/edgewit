//! Segment replication between nodes (ADR 0100). After each commit of a primary of an index with
//! `index.replication.type: SEGMENT`, its replicas are told ([`published`]); each asks the primary for its commit, copies
//! the segment files it lacks a part at a time, and makes the commit its own ([`fetch`]). A forced refresh of the
//! primary waits for its replicas to do so, so a search on any copy sees the write. A replica that missed one looks for
//! it by itself ([`look`]).

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, TryLockError},
    time::{Duration, Instant},
};

use axum::body::Bytes;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, error::IndexError, store::CommitPoint};
use serde::{Deserialize, Serialize};

use super::{
    Cluster,
    recovery::limits,
    replication::{REFRESH, ShardOf, block_on},
    route::Context,
};

pub mod lag;
pub mod look;

/// The transport path a replica asks its primary's last commit on.
pub const COMMIT: &str = "/_cluster_internal/segments/commit";
/// The transport path a replica reads a part of one of its primary's segment files on.
pub const FILE: &str = "/_cluster_internal/segments/file";

/// The bytes of a segment file a replica asks for at once, so neither node holds a whole segment in memory.
const PART: u64 = 8 << 20;
/// How long a primary may take to answer.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A part of a primary's segment file.
#[derive(Debug, Serialize, Deserialize)]
pub struct FilePart {
    pub uuid: String,
    pub shard: u32,
    pub name: String,
    pub offset: u64,
    pub len: u64,
}

/// Tells the live replicas of shard `shard` of index `uuid`, whose primary is on this node, to copy its new commit.
/// Returns at once.
pub fn published(cluster: &Arc<Cluster>, uuid: &str, shard: u32) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let state = cluster.state();
    let Some(copies) = state.copies(uuid, shard) else {
        return;
    };
    if copies.primary.as_deref() != Some(cluster.local.id.as_str()) {
        return;
    }
    for member in copies
        .replicas
        .iter()
        .filter(|node| state.live.contains(*node))
        .filter_map(|node| state.members.get(node))
    {
        let (cluster, transport) = (Arc::clone(cluster), member.transport.clone());
        let message = ShardOf {
            uuid: uuid.to_owned(),
            shard,
        };
        runtime.spawn(async move {
            let sent = cluster
                .client
                .post_json::<_, ()>(&transport, REFRESH, &message, TIMEOUT)
                .await;
            if let Err(err) = sent {
                tracing::debug!(
                    "a replica of [{}][{}] did not copy the new segments: {}",
                    message.uuid,
                    message.shard,
                    err.message
                );
            }
        });
    }
}

/// The primary of shard `shard` of index `uuid` has a new commit: this node's replica copies it.
///
/// # Errors
///
/// As [`fetch`].
pub fn follow(cluster: &Cluster, engine: &Engine, uuid: &str, shard: u32) -> Result<(), String> {
    cluster.lags.told(uuid, shard);
    fetch(cluster, engine, uuid, shard).inspect_err(|err| {
        tracing::info!(
            "the replica of [{uuid}][{shard}] here did not copy the new segments: {err}"
        );
    })
}

/// Copies the last commit of the primary of shard `shard` of index `uuid` to this node's replica, which follows it.
/// One copy at a time for each shard; a copy that finds the replica as new as the primary does nothing.
///
/// # Errors
///
/// The primary is not reachable, or the commit changed while it was copied (the next commit, or the next [`look`], copies it).
fn fetch(cluster: &Cluster, engine: &Engine, uuid: &str, shard: u32) -> Result<(), String> {
    let serial = serial(&cluster.local.id, uuid, shard);
    let _one_at_a_time = serial
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let state = cluster.state();
    let (primary, term) = state
        .copies(uuid, shard)
        .and_then(|copies| Some((copies.primary.as_ref()?, copies.term)))
        .filter(|(node, _)| state.live.contains(*node))
        .and_then(|(node, term)| Some((state.members.get(node)?, term)))
        .ok_or_else(|| format!("[{uuid}][{shard}] has no live primary"))?;
    let shard_of = ShardOf {
        uuid: uuid.to_owned(),
        shard,
    };
    let asked = Instant::now();
    let point: CommitPoint = block_on(cluster.client.post_json(
        &primary.transport,
        COMMIT,
        &shard_of,
        TIMEOUT,
    ))
    .map_err(|err| err.message)?;
    let missing = engine
        .missing_files(uuid, shard, (&point, term))
        .map_err(|err| err.reason)?;
    let Some(missing) = missing else {
        cluster.lags.caught_up(uuid, shard, asked);
        return Ok(());
    };
    let lacks = |file: &&(String, u64)| missing.contains(&file.0);
    let mut left: u64 = point.files.iter().filter(lacks).map(|file| file.1).sum();
    cluster.lags.left(uuid, shard, left);
    for name in &missing {
        let size = point
            .files
            .iter()
            .find(|(file, _)| file == name)
            .map_or(0, |(_, size)| *size);
        let mut offset = 0;
        let mut created = false;
        engine
            .copy_segment_file((uuid, shard), name, || {
                if offset >= size && created {
                    return Ok(None);
                }
                created = true;
                if size == 0 {
                    return Ok(Some(Vec::new()));
                }
                let part = FilePart {
                    uuid: uuid.to_owned(),
                    shard,
                    name: name.clone(),
                    offset,
                    len: PART.min(size - offset),
                };
                let bytes = read_part(cluster, &primary.transport, &part)?;
                if bytes.is_empty() {
                    return Err(io::Error::other(format!("[{name}] ended early")));
                }
                offset += bytes.len() as u64;
                left = left.saturating_sub(bytes.len() as u64);
                cluster.lags.left(uuid, shard, left);
                Ok(Some(bytes.to_vec()))
            })
            .map_err(|err| err.reason)?;
    }
    engine
        .install(uuid, shard, (&point, term))
        .map_err(|err| err.reason)?;
    cluster.lags.caught_up(uuid, shard, asked);
    Ok(())
}

/// A part of a segment file of the primary at `transport`.
fn read_part(cluster: &Cluster, transport: &str, part: &FilePart) -> io::Result<Bytes> {
    let body = serde_json::to_vec(part).map_err(io::Error::other)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    let reply = block_on(cluster.client.send(
        transport,
        Method::POST,
        FILE,
        &headers,
        Bytes::from(body),
        TIMEOUT,
    ))
    .map_err(|err| io::Error::other(err.message))?;
    if reply.status.is_success() {
        Ok(reply.body)
    } else {
        Err(io::Error::other(format!(
            "[{}]: HTTP {}: {}",
            part.name,
            reply.status,
            String::from_utf8_lossy(&reply.body)
        )))
    }
}

/// One lock per replica: by node id, index uuid and shard number.
type Serials = HashMap<(String, String, u32), Arc<Mutex<()>>>;

/// The lock that keeps one copy at a time going to this node's replica of shard `shard` of index `uuid`.
fn serial(node: &str, uuid: &str, shard: u32) -> Arc<Mutex<()>> {
    static COPIES: Mutex<Option<Serials>> = Mutex::new(None);
    let mut copies = COPIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(
        copies
            .get_or_insert_with(HashMap::new)
            .entry((node.to_owned(), uuid.to_owned(), shard))
            .or_default(),
    )
}

/// Whether a copy to this node's replica of shard `shard` of index `uuid` is under way.
fn is_copying(cluster: &Cluster, uuid: &str, shard: u32) -> bool {
    let serial = serial(&cluster.local.id, uuid, shard);
    matches!(serial.try_lock(), Err(TryLockError::WouldBlock))
}

/// The transport endpoint of a primary's last commit, as its files.
pub async fn commit(State(context): State<Arc<Context>>, Json(message): Json<ShardOf>) -> Response {
    let engine = Arc::clone(&context.engine);
    let point =
        tokio::task::spawn_blocking(move || engine.commit_point(&message.uuid, message.shard))
            .await;
    match point {
        Ok(Ok(point)) => Json(point).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The transport endpoint of a part of a primary's segment file, as raw bytes.
pub async fn file(State(context): State<Arc<Context>>, Json(part): Json<FilePart>) -> Response {
    let (engine, cluster) = (Arc::clone(&context.engine), Arc::clone(&context.cluster));
    let bytes = tokio::task::spawn_blocking(move || {
        let bytes = engine.read_segment_file(
            (&part.uuid, part.shard),
            &part.name,
            part.offset,
            part.len.min(PART),
        )?;
        limits::wait_to_send_segments(&cluster.recoveries, &cluster.settings, bytes.len());
        Ok::<_, IndexError>(bytes)
    })
    .await;
    match bytes {
        Ok(Ok(bytes)) => bytes.into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
