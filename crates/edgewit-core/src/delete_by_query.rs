//! `POST /{index}/_delete_by_query` (T-148): deletes what a query matches, as one document delete each, so every
//! delete is in the WAL and acknowledged like `DELETE /{index}/_doc/{id}` (spec §3 D1). Like OpenSearch, it sees what
//! the last refresh made searchable (D6).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use tantivy::{TantivyDocument, collector::DocSetCollector, schema::Value as _};

use crate::{
    engine::Engine,
    error::IndexError,
    search::{self, Filters, compile, query::Query},
    shard::{Change, Decide, Outcome},
};

/// OpenSearch's default `scroll_size`: one batch deletes at most this many documents.
pub const BATCH_SIZE: usize = 1000;

/// What a delete by query did, as its response reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deleted {
    /// The documents the query matched (up to `max_docs`).
    pub total: u64,
    pub deleted: u64,
    pub batches: u64,
    /// Matched documents that were already gone when their delete came.
    pub version_conflicts: u64,
    /// With `conflicts=abort`, the first conflicting document: its index and id.
    pub conflict: Option<(String, String)>,
}

/// The parts of a delete by query request.
#[derive(Debug, Clone)]
pub struct Request {
    pub query: Query,
    /// Stop after this many matches.
    pub max_docs: Option<u64>,
    /// `conflicts=proceed`: count conflicts and go on; otherwise stop at the first one.
    pub proceed: bool,
}

/// Deletes the documents `request.query` matches on the indices `expr` resolves to (aliases with filters included).
/// Refreshes each index afterwards when `refresh` is set.
///
/// # Errors
///
/// Those of a search on `expr`, or `i_o_exception` when a delete cannot be written.
pub fn run(
    engine: &Engine,
    expr: &str,
    request: &Request,
    refresh: bool,
) -> Result<Deleted, IndexError> {
    let (targets, filters) = engine.search_targets(expr)?;
    let mut outcome = Deleted::default();
    let mut left = request.max_docs.unwrap_or(u64::MAX);
    let mut batches = 0;
    for (meta, shard) in &targets {
        if left == 0 {
            break;
        }
        let ids = matching_ids(meta, shard, &request.query, &filters, left)?;
        let found = ids.len() as u64;
        left -= found;
        outcome.total += found;
        for chunk in ids.chunks(BATCH_SIZE) {
            batches += 1;
            let ops: Vec<(String, Decide<'_>)> = chunk
                .iter()
                .map(|id| {
                    let decide: Decide<'_> = Box::new(|current| {
                        Ok(if current.is_some() {
                            Change::Delete
                        } else {
                            Change::Noop
                        })
                    });
                    (id.clone(), decide)
                })
                .collect();
            for (id, result) in chunk.iter().zip(shard.write_batch(ops)) {
                if result?.outcome == Outcome::Deleted {
                    outcome.deleted += 1;
                } else {
                    outcome.version_conflicts += 1;
                    if !request.proceed {
                        outcome.conflict = Some((meta.name.clone(), id.clone()));
                        break;
                    }
                }
            }
            if outcome.conflict.is_some() {
                break;
            }
        }
        if refresh {
            shard.refresh()?;
        }
        if outcome.conflict.is_some() {
            break;
        }
    }
    outcome.batches = batches;
    Ok(outcome)
}

/// The `_id`s of up to `limit` documents `query` matches on one index, through its alias filter.
fn matching_ids(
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
        peers: &[],
    };
    let effective = search::filtered(query, filters, &meta.name);
    let compiled = compile::compile(&effective, &ctx).map_err(|err| err.on_shard(&meta.name))?;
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
