//! Lucene's hit count shortcut for `exists` on a `text` field (ADR 0011). Lucene counts the hits of such a query in a
//! segment without deleted documents from the field's term statistics, which leave out values without tokens (such
//! as `""`), although the query matches them. OpenSearch's `hits.total` and `_count` show that count, so Edgewit
//! takes those documents off its own.

use tantivy::Searcher;

use super::{bm25, query::Query};
use crate::{
    fields::lookup,
    mapping::{FieldType, Mappings},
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

#[cfg(test)]
mod tests;
