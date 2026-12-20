//! Recovery (ADR 0024): a primary brings a replica that is not in sync up to date: with only the operations it missed
//! when it can ([`catch_up`], ADR 0052), else by copying its whole shard. The copy goes in parts of
//! at most [`PART_BYTES`], so neither node holds a whole shard as one request body and the transport can keep its
//! body limit. The first part replaces the replica ([`RECOVER`]); every later part extends it ([`RECOVER_MORE`]),
//! on a path of its own, so a node that does not know parts refuses them instead of taking each for a whole copy.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Command, state::CopyOf};
use edgewit_core::{engine::Engine, error::IndexError, wal::Record};

use super::{
    Cluster,
    replication::{Records, block_on, check, not_primary},
    route::Context,
};

/// The transport path of the first part of a whole copy of a shard: replaces the replica.
pub const RECOVER: &str = "/_cluster_internal/recover";
/// The transport path of every later part: extends the replica the first part started.
pub const RECOVER_MORE: &str = "/_cluster_internal/recover/more";

/// How long a replica may take to take one part of a copy.
const RECOVER_TIMEOUT: Duration = Duration::from_secs(600);

/// The most bytes of documents one part carries, unless a single document is larger.
pub const PART_BYTES: usize = 8 * 1024 * 1024;

/// What one record adds to a part: its document, id and a margin for the JSON around them.
pub(super) fn record_bytes(record: &Record) -> usize {
    record.source.as_ref().map_or(0, String::len) + record.id.len() + 64
}

/// `records` cut into consecutive parts of at most `limit` bytes each ([`record_bytes`]), every part holding at least
/// one record. No records give one empty part, so even an empty copy replaces the replica.
#[must_use]
pub fn parts(records: &[Record], limit: usize) -> Vec<&[Record]> {
    let mut parts = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (at, record) in records.iter().enumerate() {
        let bytes = record_bytes(record);
        if at > start && size + bytes > limit {
            parts.push(&records[start..at]);
            (start, size) = (at, 0);
        }
        size += bytes;
    }
    parts.push(&records[start..]);
    parts
}

pub mod catch_up;
pub mod log;

/// Brings the replica on `node` of this node's primary of shard `shard` of `uuid` up to date and reports it in sync,
/// while no write reaches the shard: with the operations it missed when this primary still holds them all, else with
/// a whole copy.
pub(super) fn copy_to(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
    node: &str,
) -> Result<(), IndexError> {
    match catch_up::send(cluster, engine, uuid, shard, node) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(err) => tracing::info!("catching up [{uuid}][{shard}] on [{node}]: {}", err.reason),
    }
    copy_whole(cluster, engine, uuid, shard, node)
}

/// Copies this node's primary of shard `shard` of `uuid` whole to the replica on `node` and reports it in sync.
fn copy_whole(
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
        for (number, part) in parts(records, PART_BYTES).into_iter().enumerate() {
            let message = Records {
                uuid: uuid.to_owned(),
                shard,
                term: copies.term,
                primary: cluster.local.id.clone(),
                state_version: cluster.synced(),
                records: part.to_vec(),
                next_seq_no: Some(next_seq_no),
            };
            let path = if number == 0 { RECOVER } else { RECOVER_MORE };
            block_on(cluster.client.post_json::<_, u64>(
                &member.transport,
                path,
                &message,
                RECOVER_TIMEOUT,
            ))
            .map_err(|err| failed(err.message))?;
        }
        claim_in_sync(cluster, uuid, shard, node, copies.term)
    })
}

/// Reports the replica on `node` in sync in `term` and waits until this node holds that state, so no later write
/// skips the replica.
fn claim_in_sync(
    cluster: &Cluster,
    uuid: &str,
    shard: u32,
    node: &str,
    term: u64,
) -> Result<(), IndexError> {
    let failed = |reason: String| IndexError {
        reason,
        ..IndexError::shard_unavailable(uuid, shard)
    };
    let command = Command::InSync(CopyOf {
        uuid: uuid.to_owned(),
        shard,
        node: node.to_owned(),
        term,
    });
    let version = block_on(cluster.propose_anywhere(command)).map_err(failed)?;
    if block_on(cluster.wait_synced(version)) {
        Ok(())
    } else {
        Err(failed("the cluster state did not arrive".to_owned()))
    }
}

/// The transport endpoint of the first part of a whole copy: replaces this node's replica with it.
pub async fn recover(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    take_part(&context, message, true).await
}

/// The transport endpoint of a later part of a whole copy: adds it to this node's replica.
pub async fn recover_more(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    take_part(&context, message, false).await
}

async fn take_part(context: &Context, message: Records, first: bool) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let recoveries = &context.cluster.recoveries;
    if first {
        let local = &context.cluster.local.id;
        recoveries.start(&message.uuid, message.shard, &message.primary, local, false);
    }
    let (uuid, shard) = (message.uuid.clone(), message.shard);
    let received = received(&message.records);
    let engine = Arc::clone(&context.engine);
    let next = message.next_seq_no.unwrap_or_default();
    let restored = tokio::task::spawn_blocking(move || {
        if first {
            engine.restore_replica(
                &message.uuid,
                message.shard,
                &message.records,
                next,
                message.term,
            )
        } else {
            engine.extend_replica(
                &message.uuid,
                message.shard,
                &message.records,
                next,
                message.term,
            )
        }
    })
    .await;
    match restored {
        Ok(Ok(())) => {
            recoveries.add(&uuid, shard, received.0, received.1);
            Json(next).into_response()
        }
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// How many operations `records` hold, and their bytes.
pub(super) fn received(records: &[Record]) -> (u64, u64) {
    let bytes: usize = records.iter().map(record_bytes).sum();
    (records.len() as u64, bytes as u64)
}

#[cfg(test)]
mod tests;
