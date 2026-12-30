//! `POST /_reindex`: copies the documents a query matches from one index expression into another index, with their
//! ids and the sources the last refresh left, as far as the user may read them. Each node copies its own primaries; the writes go through `write`, which is `_bulk` on a
//! single node and the cluster's `_bulk` in a cluster, so every copy is acknowledged like a document write.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use std::borrow::Cow;

use crate::{
    bulk::{Action, Operation, Payload},
    catalog::IndexMeta,
    delete_by_query::BATCH_SIZE,
    engine::Engine,
    error::IndexError,
    if_match::IfMatch,
    if_version::IfVersion,
    matches::pick::{First, Pick, Reads},
    painless::Definition,
    progress::{Progress, Status},
    restrict,
    search::{Filters, Target, request::SearchRequest},
    store::StoredDoc,
};

/// The parts of a reindex request.
#[derive(Debug, Clone)]
pub struct Request {
    /// The source index expression.
    pub source: String,
    /// What it searches for: a query, and which of the matches it takes.
    pub search: SearchRequest,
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
    /// `dest.version_type`: who counts the versions of the copies (ADR 0303).
    pub versions: IfVersion,
    /// What changes each document on its way (ADR 0486).
    pub script: Option<Definition>,
    /// Copies what the mappings of the source leave out of `_source` too (ADR 0365), for a resize.
    pub whole: bool,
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
    Deleted,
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
    pub deleted: u64,
    pub noops: u64,
    pub batches: u64,
    pub version_conflicts: u64,
    /// The failure that stopped the request, if one did.
    pub failures: Vec<Failure>,
    /// Stopped by a cancel through the tasks API.
    pub cancelled: bool,
    /// The search took longer than its `timeout`: nothing was copied.
    pub timed_out: bool,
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
            deleted: self.deleted,
            batches: self.batches,
            version_conflicts: self.version_conflicts,
            noops: self.noops,
        }
    }
}

const CONFLICT: &str = "version_conflict_engine_exception";

/// Copies what `request.search` finds on `targets`, this node's primaries of `request.source`, through `filters` into `request.dest`, one batch
/// at a time through `write`, which answers one [`Applied`] per operation. Keeps its counters in `progress` after
/// each batch, waits as its pace asks, and stops before the next one once `progress` is cancelled.
///
/// # Errors
///
/// Those of a search on the source, of reading a document, or of `write`.
pub fn run(
    engine: &Engine,
    (mut targets, filters): (Vec<Target>, Filters),
    request: &Request,
    progress: &Progress,
    write: &mut dyn FnMut(Vec<Operation>) -> Result<Vec<Applied>, IndexError>,
) -> Result<Reindexed, IndexError> {
    reach(engine, &mut targets, request);
    let mut done = Reindexed::default();
    let mut copied = 0;
    let pick = Pick {
        targets: &targets,
        request: &request.search,
        filters: &filters,
    };
    let Some(mut reads) = Reads::new(pick, request.max_docs.unwrap_or(u64::MAX))? else {
        done.timed_out = true;
        return Ok(done);
    };
    let size = request.size.clamp(1, BATCH_SIZE * 10);
    for target in &targets {
        let Some(mut matches) = reads.next().transpose()? else {
            break;
        };
        if !request.whole {
            matches = matches.with_source(&target.0)?;
        }
        done.total += matches.total();
        progress.set(done.status());
        let origin = |doc: &StoredDoc| Origin {
            index: target.0.name.clone(),
            routing: doc.routing.clone(),
            version: Some(doc.version),
        };
        let copy = |(id, doc): (String, StoredDoc)| {
            (
                origin(&doc),
                Operation {
                    action: if request.create {
                        Action::Create
                    } else {
                        Action::Index
                    },
                    index: request.dest.clone(),
                    id: Some(id),
                    routing: request.routing.of(doc.routing),
                    payload: Payload::Source(shown(&target.0, doc.source, request.whole)),
                    pipeline: request.pipeline.clone(),
                    if_match: IfMatch::at(request.versions.of(doc.version)),
                },
            )
        };
        for operations in matches.batches(size, copy) {
            if progress.is_cancelled() {
                done.cancelled = true;
                return Ok(done);
            }
            done.batches += 1;
            let operations = operations?;
            let batch = operations.len();
            let (operations, noops) = scripted(request.script.as_ref(), operations)?;
            done.noops += noops;
            let going = done.add_batch(write(operations)?, request.proceed);
            progress.set(done.status());
            if !going {
                return Ok(done);
            }
            copied += batch as u64;
            if Some(copied) != request.max_docs {
                progress.pace().wait_after(batch);
            }
        }
    }
    Ok(done)
}

/// Leaves of `targets` those that the routing of the aliases in `request.source` reaches.
fn reach(engine: &Engine, targets: &mut Vec<Target>, request: &Request) {
    let routes = engine.catalog().routes(&request.source, None);
    targets.retain(|(meta, shard)| routes.reach(meta, shard.number()));
}

/// What [`run`] would copy with a `max_docs` of `limit`.
///
/// # Errors
///
/// Those of the search.
pub fn first(
    engine: &Engine,
    (mut targets, filters): (Vec<Target>, Filters),
    request: &Request,
    limit: u64,
) -> Result<First, IndexError> {
    reach(engine, &mut targets, request);
    let pick = Pick {
        targets: &targets,
        request: &request.search,
        filters: &filters,
    };
    pick.first(limit)
}

/// `source`, a document's of `meta`, as the user may read it, or all of it that their roles show for a `whole` copy.
fn shown(meta: &IndexMeta, source: String, whole: bool) -> String {
    let read = if whole {
        restrict::source
    } else {
        restrict::shown
    };
    match read(meta, source.as_bytes()) {
        Cow::Owned(shown) => String::from_utf8_lossy(&shown).into_owned(),
        Cow::Borrowed(_) => source,
    }
}

/// Counts one written document; `false` when its failure stops the request.
fn count(done: &mut Reindexed, applied: Applied, proceed: bool) -> bool {
    match applied {
        Applied::Created => done.created += 1,
        Applied::Updated => done.updated += 1,
        Applied::Deleted => done.deleted += 1,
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

mod scripted;

pub use scripted::{Origin, scripted};

#[cfg(test)]
mod tests;
