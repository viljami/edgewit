//! `POST /_reindex`: copies the documents a query matches from one index expression into another index, with their
//! ids and current sources. Each node copies its own primaries; the writes go through `write`, which is `_bulk` on a
//! single node and the cluster's `_bulk` in a cluster, so every copy is acknowledged like a document write.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use crate::{
    bulk::{Action, Operation, Payload},
    delete_by_query::{BATCH_SIZE, matching_ids},
    engine::Engine,
    error::IndexError,
    if_match::IfMatch,
    progress::{Progress, Status},
    search::query::Query,
};

/// The parts of a reindex request.
#[derive(Debug, Clone)]
pub struct Request {
    /// The source index expression.
    pub source: String,
    pub query: Query,
    /// Documents per batch: `source.size`, 1000 by default.
    pub size: usize,
    pub max_docs: Option<u64>,
    /// `conflicts=proceed`: count conflicts and go on; otherwise stop at the first one.
    pub proceed: bool,
    pub dest: String,
    /// `dest.op_type: create`: only documents missing from `dest` are written.
    pub create: bool,
    /// `dest.pipeline`: the ingest pipeline each copy runs.
    pub pipeline: Option<String>,
    pub routing: Routing,
}

/// `dest.routing`: the routing of each copy (ADR 0097).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Routing {
    /// `keep`: the one its document has.
    #[default]
    Keep,
    /// `discard`: none.
    Discard,
    /// `=value`: this one.
    Set(String),
}

impl Routing {
    /// The routing of the copy of a document with `routing`.
    #[must_use]
    pub fn of(&self, routing: Option<String>) -> Option<String> {
        match self {
            Self::Keep => routing,
            Self::Discard => None,
            Self::Set(value) => Some(value.clone()),
        }
    }
}

/// What became of one copied document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Created,
    Updated,
    Noop,
    Failed(Failure),
}

/// A document that could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub index: String,
    pub id: String,
    /// OpenSearch's error `type`.
    pub kind: String,
    pub reason: String,
    pub status: u16,
}

/// What a reindex did, as its response reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reindexed {
    pub total: u64,
    pub created: u64,
    pub updated: u64,
    pub noops: u64,
    pub batches: u64,
    pub version_conflicts: u64,
    /// The failure that stopped the request, if one did.
    pub failures: Vec<Failure>,
    /// Stopped by a cancel through the tasks API.
    pub cancelled: bool,
}

impl Reindexed {
    /// Adds what became of one batch; `false` when a failure stops the request. The whole batch was written: every
    /// item counts, as in OpenSearch, before a failure stops the copy.
    pub fn add_batch(&mut self, applied: Vec<Applied>, proceed: bool) -> bool {
        let mut going = true;
        for applied in applied {
            going &= count(self, applied, proceed);
        }
        going
    }

    /// The counters, as a task shows them.
    #[must_use]
    pub fn status(&self) -> Status {
        Status {
            total: self.total,
            created: self.created,
            updated: self.updated,
            batches: self.batches,
            version_conflicts: self.version_conflicts,
            noops: self.noops,
            ..Status::default()
        }
    }
}

const CONFLICT: &str = "version_conflict_engine_exception";

/// Copies what `request.query` matches on this node's primaries of `request.source` into `request.dest`, one batch
/// at a time through `write`, which answers one [`Applied`] per operation. Keeps its counters in `progress` after
/// each batch, and stops before the next one once `progress` is cancelled.
///
/// # Errors
///
/// Those of a search on the source, of reading a document, or of `write`.
pub fn run(
    engine: &Engine,
    request: &Request,
    progress: &Progress,
    write: &mut dyn FnMut(Vec<Operation>) -> Result<Vec<Applied>, IndexError>,
) -> Result<Reindexed, IndexError> {
    let (mut targets, filters) = engine.search_targets(&request.source)?;
    let routes = engine.catalog().routes(&request.source, None);
    targets.retain(|(meta, shard)| routes.reach(meta, shard.number()));
    let mut done = Reindexed::default();
    let mut left = request.max_docs.unwrap_or(u64::MAX);
    let size = request.size.clamp(1, BATCH_SIZE * 10);
    for (meta, shard) in &targets {
        if left == 0 || !done.failures.is_empty() {
            break;
        }
        let ids = matching_ids(meta, shard, &request.query, &filters, left)?;
        left -= ids.len() as u64;
        done.total += ids.len() as u64;
        progress.set(done.status());
        for chunk in ids.chunks(size) {
            if progress.is_cancelled() {
                done.cancelled = true;
                return Ok(done);
            }
            let mut operations = Vec::with_capacity(chunk.len());
            for id in chunk {
                // A document deleted since the search is not copied.
                if let Some(doc) = shard.get(id)? {
                    operations.push(Operation {
                        action: if request.create {
                            Action::Create
                        } else {
                            Action::Index
                        },
                        index: request.dest.clone(),
                        id: Some(id.clone()),
                        routing: request.routing.of(doc.routing),
                        payload: Payload::Source(doc.source),
                        pipeline: request.pipeline.clone(),
                        if_match: IfMatch::default(),
                    });
                }
            }
            done.batches += 1;
            if operations.is_empty() {
                continue;
            }
            let going = done.add_batch(write(operations)?, request.proceed);
            progress.set(done.status());
            if !going {
                return Ok(done);
            }
        }
    }
    Ok(done)
}

/// Counts one written document; `false` when its failure stops the request.
fn count(done: &mut Reindexed, applied: Applied, proceed: bool) -> bool {
    match applied {
        Applied::Created => done.created += 1,
        Applied::Updated => done.updated += 1,
        Applied::Noop => done.noops += 1,
        Applied::Failed(failure) if failure.kind == CONFLICT => {
            done.version_conflicts += 1;
            if !proceed {
                done.failures.push(failure);
                return false;
            }
        }
        Applied::Failed(failure) => {
            done.failures.push(failure);
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;
