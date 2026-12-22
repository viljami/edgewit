//! Catching a replica up (ADR 0052, ADR 0128): a replica that agrees with the primary on every operation below some
//! `_seq_no` gets only the documents written since and the deletes since, instead of a whole copy. The primary asks
//! the replica what it holds ([`CHECKPOINT`]), then sends the changes in parts ([`CATCH_UP`]) while no write reaches
//! the shard. One that holds writes the primary never got first answers which documents those are ([`WRITTEN`]), and
//! gets them back as the primary holds them. A replica the primary cannot be certain about is copied whole.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, error::IndexError, shard::Checkpoint};

use super::{
    super::{
        replication::{Records, block_on, check},
        route::Context,
    },
    Replica,
};

/// The transport path a primary asks a replica's checkpoint on.
pub const CHECKPOINT: &str = "/_cluster_internal/recover/checkpoint";
/// The transport path of one part of the changes a replica missed.
pub const CATCH_UP: &str = "/_cluster_internal/recover/catch_up";

/// The transport path a primary asks on which documents a replica wrote or deleted from `next_seq_no` on, to take it
/// back to there (ADR 0128). An older release does not know it, and is copied whole.
pub const WRITTEN: &str = "/_cluster_internal/recover/written";

/// How long a replica may take to answer its checkpoint, or which documents it wrote.
const CHECKPOINT_TIMEOUT: Duration = Duration::from_secs(30);

/// Catches up `replica` and reports it in sync; returns whether that report succeeded. Returns `None`, having changed
/// nothing, when it must be copied whole: it runs a version that cannot be caught up, holds no copy or one of a term
/// this primary does not know, does not know which of its writes this primary never got, or is further behind than the
/// deletes this primary keeps.
///
/// # Errors
///
/// This node is not the primary, or the changes could not be sent.
pub(super) fn send(
    replica: &Replica<'_>,
    engine: &Engine,
) -> Result<Option<Result<(), IndexError>>, IndexError> {
    let (transport, ask) = replica.message()?;
    let Ok(held) = block_on(replica.cluster.client.post_json::<_, Checkpoint>(
        &transport,
        CHECKPOINT,
        &ask,
        CHECKPOINT_TIMEOUT,
    )) else {
        return Ok(None);
    };
    let (uuid, shard) = (replica.uuid, replica.shard);
    let written = |seq_no| {
        let ask = Records {
            next_seq_no: Some(seq_no),
            ..ask
        };
        block_on(replica.cluster.client.post_json::<_, Option<Vec<String>>>(
            &transport,
            WRITTEN,
            &ask,
            CHECKPOINT_TIMEOUT,
        ))
        .ok()
        .flatten()
    };
    engine.with_changes(uuid, shard, &held, written, |source| {
        let Some(source) = source else {
            return Ok(None);
        };
        let (term, next_seq_no, operations) =
            (source.term, source.next_seq_no, source.records.len());
        replica.send(&source, |message, repair, first| {
            repair.from = first.then_some(held);
            message.next_seq_no = repair.last.then_some(next_seq_no);
            CATCH_UP
        })?;
        tracing::info!(
            "caught up [{uuid}][{shard}] on [{}] from term {} and seq_no {} with {operations} operations",
            replica.node,
            held.term,
            held.next_seq_no,
        );
        Ok(Some(replica.claim(term)))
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
        Ok(held) => Json(held).into_response(),
        Err(err) => (StatusCode::NOT_FOUND, err.reason).into_response(),
    }
}

/// The transport endpoint of a primary asking which documents this node's replica wrote or deleted from `next_seq_no`
/// on; `null` when the replica cannot tell.
pub async fn written(
    State(context): State<Arc<Context>>,
    Json(message): Json<Records>,
) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let (cluster, engine) = (Arc::clone(&context.cluster), Arc::clone(&context.engine));
    let answered = tokio::task::spawn_blocking(move || {
        super::refuse_in_sync(&cluster, &message)?;
        let from = message.next_seq_no.unwrap_or_default();
        engine.written_since(&message.uuid, message.shard, from)
    })
    .await;
    match answered {
        Ok(Ok(ids)) => Json(ids).into_response(),
        Ok(Err(err)) => (StatusCode::SERVICE_UNAVAILABLE, err.reason).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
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
    let (cluster, engine) = (Arc::clone(&context.cluster), Arc::clone(&context.engine));
    let applied = tokio::task::spawn_blocking(move || {
        if message
            .repair
            .as_ref()
            .is_some_and(|repair| repair.from.is_some())
        {
            super::refuse_in_sync(&cluster, &message)?;
        }
        engine.catch_up_replica(
            &message.uuid,
            message.shard,
            &message.records,
            message.next_seq_no,
            (message.term, message.repair),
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
