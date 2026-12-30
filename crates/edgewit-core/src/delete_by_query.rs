//! `POST /{index}/_delete_by_query` (T-148) and `POST /{index}/_update_by_query`: deletes, or writes again, what a
//! query matches, as one document write each, so every write is in the WAL and acknowledged like a single document
//! write (spec §3 D1). Like OpenSearch, they see what the last refresh made searchable (D6).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    if_match::IfMatch,
    matches::pick::{Pick, Reads},
    painless::Definition,
    progress::{Progress, Status},
    search::{Filters, Target, limits, request::SearchRequest},
    settings::Level,
    shard::{Change, Decide, Shard},
};

/// OpenSearch's default `scroll_size`: one batch deletes at most this many documents.
pub const BATCH_SIZE: usize = 1000;

/// What a delete or update by query did, as its response reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deleted {
    /// The documents the query matched (up to `max_docs`).
    pub total: u64,
    pub deleted: u64,
    /// Documents written again with their current source (`_update_by_query`).
    pub updated: u64,
    /// Documents that a script leaves as they are.
    pub noops: u64,
    pub batches: u64,
    /// Matched documents that were changed or gone when their write came.
    pub version_conflicts: u64,
    /// What stopped the request, in its last batch. A conflict does with
    /// `conflicts=abort`, and what a pipeline fails on always.
    pub failures: Vec<Failure>,
    /// Stopped by a cancel through the tasks API.
    pub cancelled: bool,
    /// The search took longer than its `timeout`: nothing was done.
    pub timed_out: bool,
}

/// A document that could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub index: String,
    pub id: String,
    pub error: IndexError,
}

impl Deleted {
    fn status(&self, batches: u64) -> Status {
        Status {
            total: self.total,
            deleted: self.deleted,
            updated: self.updated,
            noops: self.noops,
            batches,
            version_conflicts: self.version_conflicts,
            ..Status::default()
        }
    }
}

/// What a by query request does to each match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rewrite {
    #[default]
    Delete,
    /// Writes the current source again, or what a script makes of it, so the document is indexed with today's mappings.
    Update,
}

impl Rewrite {
    fn level(self) -> Level {
        match self {
            Self::Delete => Level::Delete,
            Self::Update => Level::Write,
        }
    }
}

/// A document that is written again, as the query found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub routing: Option<String>,
    pub source: String,
    seq_no: u64,
    /// Whether a script deletes it.
    is_deleted: bool,
}

impl Found {
    /// The write of the document: what its pipelines `left` when any ran, else what it is.
    fn write<'a>(
        &self,
        (meta, shard): (&IndexMeta, &Shard),
        rewrite: Rewrite,
        left: Option<Left>,
    ) -> (String, Decide<'a>) {
        let is_deleted = self.is_deleted || rewrite == Rewrite::Delete;
        let decide: Decide<'a> = Box::new(move |current| {
            Ok(match current {
                None => Change::Noop,
                Some(_) if is_deleted => Change::Delete,
                Some(doc) => match left {
                    None => Change::Index(doc.source.clone()),
                    Some(left) => left?.map_or(Change::Noop, Change::Index),
                },
            })
        });
        // Only the document the query saw: one written since may not match it.
        let term = shard.primary_term();
        let unchanged = IfMatch::of(self.seq_no, term);
        let id = self.id.clone();
        let write = unchanged.guard(meta, &id, term, decide);
        (id, write)
    }
}

/// What `pipelines` leave of a document; `None` when they drop it.
pub type Left = Result<Option<String>, IndexError>;

/// Runs the ingest pipelines of the documents that an update by query writes again.
pub trait Pipelines {
    /// Whether any runs for the documents of the index `meta`.
    fn run_for(&self, meta: &IndexMeta) -> bool;

    /// What they leave of each of `found`. The fields that this adds are mapped in the index of `target`, which is then
    /// as it is after that.
    fn run(&self, target: &mut Target, found: &[Found]) -> Vec<Left>;
}

/// The parts of a delete or update by query request.
#[derive(Debug, Clone)]
pub struct Request {
    pub rewrite: Rewrite,
    /// What changes each document of an update (ADR 0486).
    pub script: Option<Definition>,
    /// What it searches for: a query, and which of the matches it takes.
    pub search: SearchRequest,
    /// Stop after this many matches.
    pub max_docs: Option<u64>,
    /// `scroll_size`: how many documents a batch has at most.
    pub batch: usize,
    /// `conflicts=proceed`: count conflicts and go on; otherwise stop after the batch with the first one.
    pub proceed: bool,
}

/// Deletes, or writes again, the documents `request.search` finds in `targets`, this node's primaries of the
/// indices the request names, through the `filters` of their aliases. What is written again goes through `pipelines` first. Refreshes each index afterwards when `refresh` is
/// set. Keeps its counters in `progress` after each batch, waits as its pace asks, and stops before the next one once
/// `progress` is cancelled.
///
/// # Errors
///
/// Those of a search, or `i_o_exception` when a delete cannot be written.
pub fn run(
    (targets, filters): (&[Target], &Filters),
    request: &Request,
    pipelines: &dyn Pipelines,
    refresh: bool,
    progress: &Progress,
) -> Result<Deleted, IndexError> {
    let mut outcome = Deleted::default();
    let (mut batches, mut done) = (0, 0);
    fits(targets, request.batch)?;
    let pick = Pick {
        targets,
        request: &request.search,
        filters,
    };
    let Some(mut reads) = Reads::new(pick, request.max_docs.unwrap_or(u64::MAX))? else {
        outcome.timed_out = true;
        return Ok(outcome);
    };
    for target in targets {
        // As its pipelines leave it.
        let mut now = target.clone();
        let (meta, _) = target;
        let runs = request.rewrite == Rewrite::Update
            && (request.script.is_some() || pipelines.run_for(meta));
        meta.settings.followed(&meta.name)?;
        let Some(mut matches) = reads.next().transpose()? else {
            break;
        };
        if request.rewrite == Rewrite::Update {
            matches = matches.with_source(meta)?;
        }
        let found = matches.total();
        if found > 0 {
            meta.settings
                .allow_client(&meta.name, request.rewrite.level())?;
        }
        outcome.total += found;
        progress.set(outcome.status(batches));
        for batch in matches.batches(request.batch, |(id, doc)| Found {
            id,
            routing: doc.routing.filter(|_| runs),
            source: if runs { doc.source } else { String::new() },
            seq_no: doc.seq_no,
            is_deleted: false,
        }) {
            if progress.is_cancelled() {
                outcome.cancelled = true;
                break;
            }
            batches += 1;
            let mut batch = batch?;
            let read = batch.len();
            let mut left: Vec<Option<Left>> = if let Some(script) = &request.script {
                scripted::run(script, &now.0.name, &mut batch)?
            } else {
                vec![None; read]
            };
            outcome.noops += (read - batch.len()) as u64;
            if runs {
                scripted::through(pipelines, &mut now, &batch, &mut left);
            }
            let (meta, shard) = &now;
            let ops = batch.iter().zip(left);
            let ops = ops.map(|(found, left)| found.write((meta, shard), request.rewrite, left));
            let failure = |id: &str, error| Failure {
                index: meta.name.clone(),
                id: id.to_owned(),
                error,
            };
            for (Found { id, is_deleted, .. }, result) in
                batch.iter().zip(shard.write_batch(ops.collect()))
            {
                match result {
                    Ok(_) if *is_deleted || request.rewrite == Rewrite::Delete => {
                        outcome.deleted += 1;
                    }
                    Ok(_) => outcome.updated += 1,
                    Err(err) if err.kind == ErrorKind::VersionConflictEngineException => {
                        outcome.version_conflicts += 1;
                        if !request.proceed {
                            outcome.failures.push(failure(id, err));
                        }
                    }
                    Err(err) if runs && err.kind != ErrorKind::IoException => {
                        outcome.failures.push(failure(id, err));
                    }
                    Err(err) => return Err(err),
                }
            }
            progress.set(outcome.status(batches));
            if !outcome.failures.is_empty() {
                break;
            }
            done += read as u64;
            if Some(done) != request.max_docs {
                progress.pace().wait_after(read);
            }
        }
        if refresh {
            now.1.refresh_copies()?;
        }
        if !outcome.failures.is_empty() || outcome.cancelled {
            break;
        }
    }
    outcome.batches = batches;
    Ok(outcome)
}

/// Refuses a batch of more documents than a search of one of `targets` may find.
fn fits(targets: &[Target], batch: usize) -> Result<(), IndexError> {
    for (meta, _) in targets {
        let limit = meta.settings.limits.result_window();
        if u64::try_from(batch).unwrap_or(u64::MAX) > limit {
            return Err(limits::batch_too_large(limit, batch).on_shard(&meta.name));
        }
    }
    Ok(())
}

mod scripted;

#[cfg(test)]
mod tests;
