//! Lucene's hit count shortcut for `exists` on a `text` field (ADR 0011). Lucene counts the hits of such a query in a
//! segment without deleted documents from the field's term statistics, which leave out values without tokens (such
//! as `""`), although the query matches them. OpenSearch's `hits.total` and `_count` show that count, so Edgewit
//! takes those documents off its own, here for `_count`.

use tantivy::{Searcher, collector::Count};

use super::{
    Filters, Target, aliased, bm25, clauses, compile::Context, filtered, nested::Nesting, now,
    query::Query,
};
use crate::{
    error::IndexError,
    fields::lookup,
    mapping::{FieldType, Mappings},
    stop,
};

/// How many of `query`'s matches Lucene's count leaves out on `searcher`.
#[must_use]
pub fn uncounted(query: &Query, mappings: &Mappings, searcher: &Searcher) -> u64 {
    match exists_path(query) {
        Some(path) if matches!(lookup(mappings, path), Some(FieldType::Text(_))) => {
            bm25::uncounted(searcher, path)
        }
        _ => 0,
    }
}

/// The field of an `exists` query, alone or as the only clause Lucene's rewrite leaves of a `bool`: one `must`, one
/// `should`, or any number of `filter`s (identical filters merge, and a filter that is also a `must` goes).
fn exists_path(query: &Query) -> Option<&str> {
    match query {
        Query::Exists { field, .. } => Some(field),
        Query::Bool(bool) if bool.must_not.is_empty() && bool.minimum_should_match.is_none() => {
            let single = matches!(
                (bool.must.len(), bool.should.len(), bool.filter.is_empty()),
                (1, 0, _) | (0, 1, true) | (0, 0, false)
            );
            let mut paths = bool
                .must
                .iter()
                .chain(&bool.should)
                .chain(&bool.filter)
                .map(exists_path);
            let first = paths.next()??;
            (single && paths.all(|path| path == Some(first))).then_some(first)
        }
        _ => None,
    }
}

/// Counts the documents `query` matches on `targets`.
///
/// # Errors
///
/// As [`super::search`] for a query a field cannot hold.
pub fn count(targets: &[Target], query: &Query) -> Result<u64, IndexError> {
    count_filtered(targets, query, &Filters::new())
}

/// Counts the documents `query` matches on `targets`, each through its alias filter (T-147).
///
/// # Errors
///
/// As [`super::search`] for a query a field cannot hold.
pub fn count_filtered(
    targets: &[Target],
    query: &Query,
    filters: &Filters,
) -> Result<u64, IndexError> {
    let now = now();
    let mut total = 0;
    for (meta, shard) in targets {
        let query = filtered(query, filters, &meta.name);
        let query = &*aliased::query(&query, &meta.mappings);
        let searcher = shard.searcher();
        let ctx = Context {
            mappings: &meta.mappings,
            searcher: &searcher,
            schema: shard.schema_fields(),
            now,
            index: &meta.name,
            uuid: &meta.uuid,
            limits: &meta.settings.limits,
            peers: &[],
            nesting: Nesting::default(),
            shard: shard.number(),
        };
        let compiled = clauses::compile(query, &ctx).map_err(|err| err.on_shard(&meta.name))?;
        let found = searcher
            .search(&*compiled, &Count)
            .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
        stop::check()?;
        total += u64::try_from(found)
            .unwrap_or(u64::MAX)
            .saturating_sub(uncounted(query, &meta.mappings, &searcher));
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
