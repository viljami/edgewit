//! `POST /{index}/_delete_by_query` (T-148) and `POST /{index}/_update_by_query`: deletes, or writes again, what a
//! query matches, as one document write each, so every write is in the WAL and acknowledged like a single document
//! write (spec §3 D1). Like OpenSearch, they see what the last refresh made searchable (D6).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use crate::settings::Level;
use tantivy::{TantivyDocument, collector::DocSetCollector, schema::Value as _};

use crate::{
    error::IndexError,
    progress::{Progress, Status},
    search::{self, Filters, Target, clauses, compile, nested::Nesting, query::Query},
    shard::{Change, Decide, Outcome},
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
    /// Matched documents that were already gone when their delete came.
    pub version_conflicts: u64,
    /// With `conflicts=abort`, the first conflicting document: its index and id.
    pub conflict: Option<(String, String)>,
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
    /// `conflicts=proceed`: count conflicts and go on; otherwise stop at the first one.
    pub proceed: bool,
}

/// Deletes, or writes again, the documents `request.query` matches in `targets`, this node's primaries of the
/// indices the request names, through the `filters` of their aliases. Refreshes each index afterwards when `refresh` is set. Keeps its
/// counters in `progress` after each batch, and stops before the next one once `progress` is cancelled.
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
    for (meta, shard) in targets {
        if left == 0 {
            break;
        }
        meta.settings.followed(&meta.name)?;
        let ids = matching_ids(meta, shard, &request.query, filters, left)?;
        let found = ids.len() as u64;
        if found > 0 {
            meta.settings.allow(&meta.name, request.rewrite.level())?;
        }
        left -= found;
        outcome.total += found;
        progress.set(outcome.status(batches));
        for chunk in ids.chunks(BATCH_SIZE) {
            if progress.is_cancelled() {
                outcome.cancelled = true;
                break;
            }
            batches += 1;
            let ops: Vec<(String, Decide<'_>)> = chunk
                .iter()
                .map(|id| {
                    let rewrite = request.rewrite;
                    let decide: Decide<'_> = Box::new(move |current| {
                        Ok(match (current, rewrite) {
                            (None, _) => Change::Noop,
                            (Some(_), Rewrite::Delete) => Change::Delete,
                            (Some(doc), Rewrite::Update) => Change::Index(doc.source.clone()),
                        })
                    });
                    (id.clone(), decide)
                })
                .collect();
            for (id, result) in chunk.iter().zip(shard.write_batch(ops)) {
                let written = result?.outcome;
                if written == Outcome::Deleted {
                    outcome.deleted += 1;
                } else if written == Outcome::Updated {
                    outcome.updated += 1;
                } else {
                    outcome.version_conflicts += 1;
                    if !request.proceed {
                        outcome.conflict = Some((meta.name.clone(), id.clone()));
                        break;
                    }
                }
            }
            progress.set(outcome.status(batches));
            if outcome.conflict.is_some() {
                break;
            }
        }
        if refresh {
            shard.refresh()?;
        }
        if outcome.conflict.is_some() || outcome.cancelled {
            break;
        }
    }
    outcome.batches = batches;
    Ok(outcome)
}

/// The `_id`s of up to `limit` documents `query` matches on one index, through its alias filter.
pub(crate) fn matching_ids(
    meta: &crate::catalog::IndexMeta,
    shard: &crate::shard::Shard,
    query: &Query,
    filters: &Filters,
    limit: u64,
) -> Result<Vec<String>, IndexError> {
    let searcher = shard.searcher();
    let schema = shard.schema_fields();
    let ctx = compile::Context {
        mappings: &meta.mappings,
        searcher: &searcher,
        schema,
        now: search::now(),
        index: &meta.name,
        uuid: &meta.uuid,
        limits: &meta.settings.limits,
        peers: &[],
        nesting: Nesting::default(),
        shard: shard.number(),
    };
    let effective = search::filtered(query, filters, &meta.name);
    let compiled = clauses::compile(&effective, &ctx).map_err(|err| err.on_shard(&meta.name))?;
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let addresses = searcher.search(&*compiled, &DocSetCollector).map_err(io)?;
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut ids = Vec::with_capacity(addresses.len().min(limit));
    for address in addresses.into_iter().take(limit) {
        let doc: TantivyDocument = searcher.doc(address).map_err(io)?;
        if let Some(id) = doc.get_first(schema.id).and_then(|value| value.as_str()) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}
