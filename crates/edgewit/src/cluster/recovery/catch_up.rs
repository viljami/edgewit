//! Catching a replica up (ADR 0052): a replica that holds every operation of the current primary term below some
//! `_seq_no` gets only the documents written since and the deletes since, instead of a whole copy. The primary asks
//! the replica for its checkpoint ([`CHECKPOINT`]), then sends the changes in parts ([`CATCH_UP`]) while no write
//! reaches the shard. A replica of another term, or one further behind than the deletes the primary keeps, is copied
//! whole.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, error::IndexError, wal::Record};
use serde::{Deserialize, Serialize};

use super::{
    super::{
        Cluster,
        replication::{Records, block_on, check, not_primary},
        route::Context,
    },
    PART_BYTES, RECOVER_TIMEOUT, claim_in_sync, parts,
};

/// The transport path a primary asks a replica's checkpoint on.
pub const CHECKPOINT: &str = "/_cluster_internal/recover/checkpoint";
/// The transport path of one part of the changes a replica missed.
pub const CATCH_UP: &str = "/_cluster_internal/recover/catch_up";

/// How long a replica may take to answer its checkpoint.
const CHECKPOINT_TIMEOUT: Duration = Duration::from_secs(30);

/// A copy's checkpoint: the primary term its documents came from, and the `_seq_no` below which it holds every
/// operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub term: u64,
    pub next_seq_no: u64,
}

/// Catches up the replica on `node` of this node's primary of shard `shard` of `uuid` and reports it in sync.
/// Returns `false`, having changed nothing, when the replica must be copied whole: it runs a version that cannot be
/// caught up, holds no copy, holds one of another term, or is further behind than the deletes this primary keeps.
///
/// # Errors
///
/// This node is not the primary, or the changes could not be sent or the replica not reported in sync.
pub(super) fn send(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
    node: &str,
) -> Result<bool, IndexError> {
    let failed = |reason: String| IndexError {
        reason,
        ..IndexError::shard_unavailable(uuid, shard)
    };
    let message = |records: &[Record], next_seq_no: Option<u64>| {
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
        let records = Records {
            uuid: uuid.to_owned(),
            shard,
            term: copies.term,
            primary: cluster.local.id.clone(),
            state_version: cluster.synced(),
            records: records.to_vec(),
            next_seq_no,
        };
        Ok((member.transport.clone(), records))
    };
    let (transport, ask) = message(&[], None)?;
    let Ok(checkpoint) = block_on(cluster.client.post_json::<_, Checkpoint>(
        &transport,
        CHECKPOINT,
        &ask,
        CHECKPOINT_TIMEOUT,
    )) else {
        return Ok(false);
    };
    if checkpoint.term != ask.term {
        return Ok(false);
    }
    engine.with_changes(uuid, shard, checkpoint.next_seq_no, |changes| {
        let Some((records, next_seq_no)) = changes else {
            return Ok(false);
        };
        let parts = parts(records, PART_BYTES);
        let last = parts.len() - 1;
        for (number, part) in parts.into_iter().enumerate() {
            let (transport, message) = message(part, (number == last).then_some(next_seq_no))?;
            if message.term != checkpoint.term {
                return Err(not_primary(uuid, shard));
            }
            block_on(cluster.client.post_json::<_, ()>(
                &transport,
                CATCH_UP,
                &message,
                RECOVER_TIMEOUT,
            ))
            .map_err(|err| failed(err.message))?;
        }
        tracing::info!(
            "caught up [{uuid}][{shard}] on [{node}] from seq_no {} with {} operations",
            checkpoint.next_seq_no,
            records.len()
        );
        claim_in_sync(cluster, uuid, shard, node, checkpoint.term).map(|()| true)
    })
}

/// The transport endpoint of a primary asking this node's replica for its [`Checkpoint`]; 404 without a copy here.
pub async fn checkpoint(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let local = &context.cluster.local.id;
    context
        .cluster
        .recoveries
        .start(&message.uuid, message.shard, &message.primary, local, true);
    match context.engine.checkpoint(&message.uuid, message.shard) {
        Ok((term, next_seq_no)) => Json(Checkpoint { term, next_seq_no }).into_response(),
        Err(err) => (StatusCode::NOT_FOUND, err.reason).into_response(),
    }
}

/// The transport endpoint of one part of the changes this node's replica missed: applies it.
pub async fn catch_up(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let (uuid, shard) = (message.uuid.clone(), message.shard);
    let (ops, bytes) = super::received(&message.records);
    let engine = Arc::clone(&context.engine);
    let applied = tokio::task::spawn_blocking(move || {
        engine.catch_up_replica(
            &message.uuid,
            message.shard,
            &message.records,
            message.next_seq_no,
        )
    })
    .await;
    match applied {
        Ok(Ok(())) => {
            context.cluster.recoveries.add(&uuid, shard, ops, bytes);
            Json(()).into_response()
        }
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
