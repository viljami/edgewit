//! Recovery (ADR 0024): a primary brings a replica that is not in sync up to date: with only the operations it missed
//! when it can ([`catch_up`], ADR 0052), else by copying its whole shard. The copy goes in parts of
//! at most [`PART_BYTES`], each read when it is sent (ADR 0475), so neither node holds a whole shard in memory and the
//! transport can keep its body limit. The first part replaces the replica ([`RECOVER`]); every later part extends it ([`RECOVER_MORE`]),
//! on a path of its own, so a node that does not know parts refuses them instead of taking each for a whole copy.

use std::{io, sync::Arc, time::Duration};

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
    Cluster, ingestion,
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

/// How many times a replica is sent what changed since the last time, before the writes wait for it.
const ROUNDS: u32 = 5;

/// Whether `source` fits in one part.
fn is_one_part(source: &Source) -> io::Result<bool> {
    let mut size = 0;
    for record in source.records.iter() {
        size += record_bytes(&record?);
        if size > PART_BYTES {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What one record adds to a part: its document, id and a margin for the JSON around them.
pub(super) fn record_bytes(record: &Record) -> usize {
    record.source.as_ref().map_or(0, String::len) + record.id.len() + 64
}

/// `records` cut into consecutive parts of at most `limit` bytes each ([`record_bytes`]), every part holding at least
/// one record, and each read when it is asked for. No records give one empty part, so even an empty copy replaces the
/// replica.
pub fn parts(
    records: impl Iterator<Item = io::Result<Record>>,
    limit: usize,
) -> impl Iterator<Item = io::Result<Vec<Record>>> {
    let mut records = records.peekable();
    let mut is_first = true;
    std::iter::from_fn(move || {
        if !std::mem::take(&mut is_first) && records.peek().is_none() {
            return None;
        }
        let (mut part, mut size) = (Vec::new(), 0);
        while let Some(record) = records.next_if(|next| {
            next.as_ref().map_or(true, |next| {
                part.is_empty() || size + record_bytes(next) <= limit
            })
        }) {
            match record {
                Ok(record) => {
                    size += record_bytes(&record);
                    part.push(record);
                }
                Err(err) => return Some(Err(err)),
            }
        }
        Some(Ok(part))
    })
}

pub mod catch_up;
pub mod limits;
pub mod log;
pub mod queue;

use catch_up::Done;

/// The replica on `node` that this node's primary of shard `shard` of `uuid` brings up to date.
struct Replica<'a> {
    cluster: &'a Arc<Cluster>,
    engine: &'a Engine,
    uuid: &'a str,
    shard: u32,
    node: &'a str,
    /// Whether its node may let it wait for a place.
    waits: bool,
    /// Whether this is a later round of the same recovery.
    is_again: bool,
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
            waits,
            is_again,
            ..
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
            waits: waits && !is_again,
            again: is_again,
        };
        Ok((member.transport.clone(), message))
    }

    /// Sends `source` in parts. `part` completes each one, told whether it is the first, and answers the path to send it
    /// on. Between parts that need not be sent in a hurry, `is_paced`, it keeps to the node's rate. Every part names its repair, and the last one carries the starts of the primary's terms (ADR 0128).
    fn send(
        &self,
        source: &Source,
        is_paced: bool,
        part: impl Fn(&mut Records, &mut Repair, bool) -> &'static str,
    ) -> Result<(), IndexError> {
        let id = random_suffix()?;
        let limit = limits::part_bytes(&self.cluster.settings, PART_BYTES);
        let mut parts = parts(source.records.iter(), limit).peekable();
        let mut first = true;
        while let Some(records) = parts.next() {
            let records = records?;
            let is_first = std::mem::take(&mut first);
            let (transport, mut message) = self.message()?;
            if message.term != source.term {
                return Err(not_primary(self.uuid, self.shard));
            }
            let last = parts.peek().is_none();
            let mut repair = Repair {
                id: id.clone(),
                from: None,
                last,
                starts: if last {
                    source.starts.clone()
                } else {
                    Vec::new()
                },
                back: source.back.filter(|_| is_first),
            };
            let bytes = records.iter().map(record_bytes).sum();
            message.records = records;
            let path = part(&mut message, &mut repair, is_first);
            message.repair = Some(repair);
            if is_paced {
                let pace = &self.cluster.recoveries.pace;
                limits::wait_to_send(pace, &self.cluster.settings, bytes);
            }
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

    /// Sends every document. Only a copy of one part, or one that `ends_it`, is made while no write reaches the shard, and
    /// is then reported in sync.
    fn send_whole(&self, engine: &Engine, ends_it: bool) -> Result<Done, IndexError> {
        let send = |source: &Source, is_paced| {
            let next_seq_no = source.next_seq_no;
            self.send(source, is_paced, |message, _, first| {
                message.next_seq_no = Some(next_seq_no);
                if first { RECOVER } else { RECOVER_MORE }
            })
        };
        let left = engine.with_snapshot(self.uuid, self.shard, |source| {
            if !ends_it && !is_one_part(&source)? {
                return Ok(Err(source));
            }
            send(&source, false)?;
            Ok(Ok(self.claim(source.term)))
        })?;
        match left {
            Ok(claimed) => Ok(Done::All(claimed)),
            Err(source) => self.unhurried(|| send(&source, true)),
        }
    }

    /// Runs `send`, which sends what a replica lacked when it began, while writes go on.
    fn unhurried(&self, send: impl FnOnce() -> Result<(), IndexError>) -> Result<Done, IndexError> {
        let key = (self.uuid.to_owned(), self.shard, self.node.to_owned());
        self.cluster.recoveries.sending.during(&key, send)?;
        Ok(Done::Some)
    }

    /// Reports the replica in sync in `term` and waits until this node holds that state, so no later write skips it.
    fn claim(&self, term: u64) -> Result<(), IndexError> {
        let shard = (self.uuid, self.shard);
        block_on(ingestion::hand_over(
            self.cluster,
            self.engine,
            shard,
            self.node,
        ))
        .map_err(|reason| self.failed(reason))?;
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

/// Whether a copy of this node's shard `shard` of `uuid` may take more than one part, so it waits for its turn.
pub(super) fn is_large(engine: &Engine, uuid: &str, shard: u32) -> bool {
    engine.size_of(uuid, shard) > PART_BYTES as u64
}

/// Brings the replica on `node` of this node's primary of shard `shard` of `uuid` up to date and reports it in sync:
/// with the operations it missed when it is certain what those are, else with a whole copy.
///
/// Writes go on while more than a part is sent (ADR 0468). What they changed meanwhile follows in the next round, and the
/// last round, which reports the replica in sync, lets no write reach the shard. A replica refuses writes that would
/// leave a gap, so it never seems to hold more than it does.
pub(super) fn copy_to(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
    node: &str,
    waits: bool,
) -> Result<(), IndexError> {
    let mut replica = Replica {
        cluster,
        engine,
        uuid,
        shard,
        node,
        waits,
        is_again: false,
    };
    // Its segments are in a repository, which every copy reads.
    if engine.is_searchable(uuid) {
        return replica.claim(replica.message()?.1.term);
    }
    let mut was_whole = false;
    for round in 1..=ROUNDS {
        let is_last = round == ROUNDS;
        let done = match catch_up::send(&replica, engine, is_last) {
            Ok(done) => done,
            Err(err) if err.reason.contains(limits::BUSY) => return Err(err),
            Err(err) => {
                tracing::info!("catching up [{uuid}][{shard}] on [{node}]: {}", err.reason);
                Done::Unknown
            }
        };
        match done {
            // The replica holds everything: when it could not be reported so, the next try finds nothing to send.
            Done::All(claimed) => return claimed,
            Done::Some => {}
            // A second whole copy would be no closer to the end than the first.
            Done::Unknown if is_last || was_whole => break,
            Done::Unknown => {
                if let Done::All(claimed) = replica.send_whole(engine, false)? {
                    return claimed;
                }
                was_whole = true;
            }
        }
        replica.is_again = true;
    }
    match replica.send_whole(engine, true)? {
        Done::All(claimed) => claimed,
        Done::Some | Done::Unknown => Err(replica.failed("the copy did not end".to_owned())),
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

/// Takes a place for the copy that `message` is a part of, or refuses it while this node takes as many as it may.
fn make_room(cluster: &Cluster, message: &Records) -> Result<(), Response> {
    let (uuid, shard) = (&message.uuid, message.shard);
    let taking = &cluster.recoveries.taking;
    let most = limits::copies(&cluster.settings, limits::TAKEN);
    if message.waits && !taking.has_room(uuid, shard, most) {
        return Err((StatusCode::TOO_MANY_REQUESTS, limits::BUSY).into_response());
    }
    if let Some(repair) = &message.repair {
        taking.took(uuid, shard, repair.last);
    }
    Ok(())
}

async fn take_part(context: &Context, message: Records, first: bool) -> Response {
    if let Err(response) = check(&context.cluster, &message).await {
        return response;
    }
    let recoveries = &context.cluster.recoveries;
    if let Err(response) = make_room(&context.cluster, &message) {
        return response;
    }
    if first && !message.again {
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
