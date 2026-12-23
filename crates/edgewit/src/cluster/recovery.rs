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
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    shard::{Repair, Source},
    sm::random_suffix,
    wal::Record,
};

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

/// The replica on `node` that this node's primary of shard `shard` of `uuid` brings up to date.
struct Replica<'a> {
    cluster: &'a Arc<Cluster>,
    uuid: &'a str,
    shard: u32,
    node: &'a str,
}

impl Replica<'_> {
    fn failed(&self, reason: String) -> IndexError {
        IndexError {
            reason,
            ..IndexError::shard_unavailable(self.uuid, self.shard)
        }
    }

    /// Where the replica is, and a message without records to it, while this node holds the primary.
    fn message(&self) -> Result<(String, Records), IndexError> {
        let Self {
            cluster,
            uuid,
            shard,
            node,
        } = *self;
        let state = cluster.state();
        let copies = state
            .copies(uuid, shard)
            .ok_or_else(|| not_primary(uuid, shard))?;
        let member = state
            .members
            .get(node)
            .ok_or_else(|| self.failed(format!("no node [{node}]")))?;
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
            records: Vec::new(),
            next_seq_no: None,
            repair: None,
        };
        Ok((member.transport.clone(), message))
    }

    /// Sends `source` in parts. `part` completes each one, told whether it is the first, and answers the path to send it
    /// on. Every part names its repair, and the last one carries the starts of the primary's terms (ADR 0128).
    fn send(
        &self,
        source: &Source,
        part: impl Fn(&mut Records, &mut Repair, bool) -> &'static str,
    ) -> Result<(), IndexError> {
        let id = random_suffix()?;
        let parts = parts(&source.records, PART_BYTES);
        let count = parts.len();
        for (number, records) in parts.into_iter().enumerate() {
            let (transport, mut message) = self.message()?;
            if message.term != source.term {
                return Err(not_primary(self.uuid, self.shard));
            }
            let last = number + 1 == count;
            let mut repair = Repair {
                id: id.clone(),
                from: None,
                last,
                starts: if last {
                    source.starts.clone()
                } else {
                    Vec::new()
                },
                back: source.back.filter(|_| number == 0),
            };
            message.records = records.to_vec();
            let path = part(&mut message, &mut repair, number == 0);
            message.repair = Some(repair);
            block_on(self.cluster.client.post_json::<_, serde::de::IgnoredAny>(
                &transport,
                path,
                &message,
                RECOVER_TIMEOUT,
            ))
            .map_err(|err| self.failed(err.message))?;
        }
        Ok(())
    }

    /// Reports the replica in sync in `term` and waits until this node holds that state, so no later write skips it.
    fn claim(&self, term: u64) -> Result<(), IndexError> {
        let command = Command::InSync(CopyOf {
            uuid: self.uuid.to_owned(),
            shard: self.shard,
            node: self.node.to_owned(),
            term,
        });
        let version = block_on(self.cluster.propose_anywhere(command))
            .map_err(|reason| self.failed(reason))?;
        if block_on(self.cluster.wait_synced(version)) {
            Ok(())
        } else {
            Err(self.failed("the cluster state did not arrive".to_owned()))
        }
    }
}

/// Brings the replica on `node` of this node's primary of shard `shard` of `uuid` up to date and reports it in sync,
/// while no write reaches the shard: with the operations it missed when it is certain what those are, else with a
/// whole copy.
pub(super) fn copy_to(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
    node: &str,
) -> Result<(), IndexError> {
    let replica = Replica {
        cluster,
        uuid,
        shard,
        node,
    };
    // Its segments are in a repository, which every copy reads.
    if engine.is_searchable(uuid) {
        return replica.claim(replica.message()?.1.term);
    }
    match catch_up::send(&replica, engine) {
        // The replica holds everything: when it could not be reported so, the next try finds nothing to send.
        Ok(Some(claimed)) => return claimed,
        Ok(None) => {}
        Err(err) => tracing::info!("catching up [{uuid}][{shard}] on [{node}]: {}", err.reason),
    }
    engine.with_snapshot(uuid, shard, |source| {
        let (term, next_seq_no) = (source.term, source.next_seq_no);
        replica.send(&source, |message, _, first| {
            message.next_seq_no = Some(next_seq_no);
            if first { RECOVER } else { RECOVER_MORE }
        })?;
        replica.claim(term)
    })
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

/// Refuses a primary's message that only a copy under repair may take, when the copy here counts as in sync: it was
/// sent for an earlier repair and arrived late, and would replace the copy, or have it take no writes.
fn refuse_in_sync(cluster: &Cluster, message: &Records) -> Result<(), IndexError> {
    let state = cluster.state();
    let in_sync = state
        .copies(&message.uuid, message.shard)
        .is_some_and(|copies| copies.in_sync.contains(&cluster.local.id));
    if in_sync {
        return Err(IndexError {
            reason: "the replica here is in sync".to_owned(),
            ..IndexError::shard_unavailable(&message.uuid, message.shard)
        });
    }
    Ok(())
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
    let (cluster, engine) = (Arc::clone(&context.cluster), Arc::clone(&context.engine));
    let next = message.next_seq_no.unwrap_or_default();
    let restored = tokio::task::spawn_blocking(move || {
        if first {
            refuse_in_sync(&cluster, &message)?;
            engine.restore_replica(
                &message.uuid,
                message.shard,
                &message.records,
                next,
                (message.term, message.repair),
            )
        } else {
            engine.extend_replica(
                &message.uuid,
                message.shard,
                &message.records,
                next,
                (message.term, message.repair),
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
