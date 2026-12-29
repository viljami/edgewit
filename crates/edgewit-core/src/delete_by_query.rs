//! `POST /{index}/_delete_by_query` (T-148) and `POST /{index}/_update_by_query`: deletes, or writes again, what a
//! query matches, as one document write each, so every write is in the WAL and acknowledged like a single document
//! write (spec §3 D1). Like OpenSearch, they see what the last refresh made searchable (D6).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use crate::{
    error::{ErrorKind, IndexError},
    if_match::IfMatch,
    matches::Matches,
    progress::{Progress, Status},
    search::{Filters, Target, limits, query::Query},
    settings::Level,
    shard::{Change, Decide},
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
    pub batches: u64,
    /// Matched documents that were changed or gone when their write came.
    pub version_conflicts: u64,
    /// With `conflicts=abort`, the conflicts of the batch that stopped the request: each document's id and its error.
    pub conflicts: Vec<(String, IndexError)>,
    /// Stopped by a cancel through the tasks API.
    pub cancelled: bool,
}

impl Deleted {
    fn status(&self, batches: u64) -> Status {
        Status {
            total: self.total,
            deleted: self.deleted,
            updated: self.updated,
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
    /// Writes the current source again (no scripts), so the document is indexed with today's mappings.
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

/// The parts of a delete or update by query request.
#[derive(Debug, Clone)]
pub struct Request {
    pub rewrite: Rewrite,
    pub query: Query,
    /// Stop after this many matches.
    pub max_docs: Option<u64>,
    /// `scroll_size`: how many documents a batch has at most.
    pub batch: usize,
    /// `conflicts=proceed`: count conflicts and go on; otherwise stop after the batch with the first one.
    pub proceed: bool,
}

/// Deletes, or writes again, the documents `request.query` matches in `targets`, this node's primaries of the
/// indices the request names, through the `filters` of their aliases. Refreshes each index afterwards when `refresh` is
/// set. Keeps its counters in `progress` after each batch, waits as its pace asks, and stops before the next one once
/// `progress` is cancelled.
///
/// # Errors
///
/// Those of a search, or `i_o_exception` when a delete cannot be written.
pub fn run(
    (targets, filters): (&[Target], &Filters),
    request: &Request,
    refresh: bool,
    progress: &Progress,
) -> Result<Deleted, IndexError> {
    let mut outcome = Deleted::default();
    let mut left = request.max_docs.unwrap_or(u64::MAX);
    let mut batches = 0;
    let mut done = 0;
    fits(targets, request.batch)?;
    for target in targets {
        let (meta, shard) = target;
        if left == 0 {
            break;
        }
        meta.settings.followed(&meta.name)?;
        let mut matches = shard
            .counters
            .pass(|| Matches::of(target, &request.query, filters, left))?;
        if request.rewrite == Rewrite::Update {
            matches = matches.with_source(meta)?;
        }
        let found = matches.total();
        if found > 0 {
            meta.settings.allow(&meta.name, request.rewrite.level())?;
        }
        left -= found;
        outcome.total += found;
        progress.set(outcome.status(batches));
        for batch in matches.batches(request.batch, |(id, doc)| (id, doc.seq_no)) {
            if progress.is_cancelled() {
                outcome.cancelled = true;
                break;
            }
            batches += 1;
            let batch = batch?;
            let term = shard.primary_term();
            let ops = batch.iter().map(|(id, seq_no)| {
                let rewrite = request.rewrite;
                let decide: Decide<'_> = Box::new(move |current| {
                    Ok(match (current, rewrite) {
                        (None, _) => Change::Noop,
                        (Some(_), Rewrite::Delete) => Change::Delete,
                        (Some(doc), Rewrite::Update) => Change::Index(doc.source.clone()),
                    })
                });
                // Only the document the query saw: one written since may not match it.
                let unchanged = IfMatch::of(*seq_no, term);
                (id.clone(), unchanged.guard(meta, id, term, decide))
            });
            for ((id, _), result) in batch.iter().zip(shard.write_batch(ops.collect())) {
                match result {
                    Ok(_) if request.rewrite == Rewrite::Delete => outcome.deleted += 1,
                    Ok(_) => outcome.updated += 1,
                    Err(err) if err.kind == ErrorKind::VersionConflictEngineException => {
                        outcome.version_conflicts += 1;
                        if !request.proceed {
                            outcome.conflicts.push((id.clone(), err));
                        }
                    }
                    Err(err) => return Err(err),
                }
            }
            progress.set(outcome.status(batches));
            if !outcome.conflicts.is_empty() {
                break;
            }
            done += batch.len() as u64;
            if Some(done) != request.max_docs {
                progress.pace().wait_after(batch.len());
            }
        }
        if refresh {
            shard.refresh_copies()?;
        }
        if !outcome.conflicts.is_empty() || outcome.cancelled {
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

#[cfg(test)]
mod tests;
