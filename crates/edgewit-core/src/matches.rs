//! The documents a query matches on one shard, as the last refresh left them: what `_reindex`, `_delete_by_query` and
//! `_update_by_query` work through, and how a user whose roles hide documents reads one by its id (ADR 0243). Their
//! sources are read from the searcher the query ran on, so nothing written since can show a document the query, or a
//! filter with it, did not see.

use std::io;

use tantivy::{DocAddress, Searcher, TantivyDocument, collector::DocSetCollector};

use crate::{
    catalog::IndexMeta,
    error::IndexError,
    search::{self, Filters, Target, aliased, clauses, compile, metadata::Names, query::Query},
    store::{SchemaFields, StoredDoc, ignored},
};

pub mod pick;

/// The documents found, held on their searcher.
pub struct Matches {
    searcher: Searcher,
    fields: SchemaFields,
    found: Vec<DocAddress>,
}

impl Matches {
    /// Up to `limit` documents `query` matches on `target`, through its filter in `filters`.
    ///
    /// # Errors
    ///
    /// Those of a search.
    pub fn of(
        target: &Target,
        query: &Query,
        filters: &Filters,
        limit: u64,
    ) -> Result<Self, IndexError> {
        let (meta, shard) = target;
        let searcher = shard.searcher();
        let query = search::filtered(query, filters, &meta.name);
        let query = &*aliased::query(&query, &meta.mappings, Some(Names::of(meta)));
        let ctx = compile::Context::of((meta, shard), &searcher, search::now());
        let compiled = clauses::compile(query, &ctx).map_err(|err| err.on_shard(&meta.name))?;
        let found = searcher
            .search(&*compiled, &DocSetCollector)
            .map_err(io::Error::other)?;
        crate::stop::check()?;
        // In the order they are stored, which OpenSearch's scroll reads them in too.
        let mut found: Vec<DocAddress> = found.into_iter().collect();
        found.sort_unstable();
        found.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(Self {
            found,
            fields: shard.schema_fields(),
            searcher,
        })
    }

    /// How many documents were found.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.found.len() as u64
    }

    /// The documents, `size` at a time: what `keep` takes of each id and what is stored.
    pub fn batches<T>(
        &self,
        size: usize,
        keep: impl Fn((String, StoredDoc)) -> T,
    ) -> impl Iterator<Item = io::Result<Vec<T>>> {
        self.found.chunks(size).map(move |batch| {
            let read = batch.iter().map(|address| self.read(*address));
            read.map(|doc| doc.map(&keep)).collect()
        })
    }

    /// Refuses to copy or rewrite the documents of an index `meta` without `_source` (ADR 0365), when there are any.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` that names the first one, and any tantivy failure.
    pub fn with_source(self, meta: &IndexMeta) -> Result<Self, IndexError> {
        match self.found.first() {
            Some(first) if !meta.mappings.source.enabled => {
                Err(IndexError::no_source(&meta.name, &self.read(*first)?.0))
            }
            _ => Ok(self),
        }
    }

    /// The first document, with its `_ignored`: the one a query for one id finds.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn first(&self) -> io::Result<Option<(StoredDoc, Vec<String>)>> {
        let Some(address) = self.found.first() else {
            return Ok(None);
        };
        let names = ignored::of(&self.searcher, *address)?;
        Ok(Some((self.read(*address)?.1, names)))
    }

    fn read(&self, address: DocAddress) -> io::Result<(String, StoredDoc)> {
        let doc: TantivyDocument = self.searcher.doc(address).map_err(io::Error::other)?;
        self.fields.stored(&doc)
    }
}

#[cfg(test)]
mod tests;
