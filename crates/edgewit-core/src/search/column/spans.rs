//! The lowest and highest value of every 1024 documents of a segment's whole-number column, and whether one of them
//! lacks a value: enough to skip a block that cannot hold a wanted value, or to put a whole block in one bucket.
//!
//! Computed the first time a segment's column asks, then kept: a segment never changes once written.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use tantivy::{
    DocId, SegmentReader,
    columnar::{Cardinality, Column},
    index::SegmentId,
};

/// Documents per block.
pub const BLOCK: DocId = 1024;

/// The cached tables past which the cache starts over.
const MAX_CACHED: usize = 1024;

/// The values one block of documents holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// The lowest and highest value, when any document of the block has one.
    pub values: Option<(i64, i64)>,
    /// Whether a document of the block has none.
    pub missing: bool,
}

/// The spans of `column`, the column of `path` in the segment `reader`, cached.
pub fn spans(reader: &SegmentReader, path: &str, column: &Column<i64>) -> Arc<Vec<Span>> {
    type Cache = BTreeMap<(SegmentId, String), Arc<Vec<Span>>>;
    static CACHE: Mutex<Cache> = Mutex::new(BTreeMap::new());
    let key = (reader.segment_id(), path.to_owned());
    if let Some(found) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Arc::clone(found);
    }
    let built = Arc::new(measure(column, reader.max_doc()));
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= MAX_CACHED {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&built));
    built
}

/// The span of every block of `max_doc` documents in `column`.
#[must_use]
pub fn measure(column: &Column<i64>, max_doc: DocId) -> Vec<Span> {
    let full = column.get_cardinality() == Cardinality::Full && column.num_docs() >= max_doc;
    let mut buffer = vec![0_i64; BLOCK as usize];
    (0..max_doc)
        .step_by(BLOCK as usize)
        .map(|start| {
            let end = start.saturating_add(BLOCK).min(max_doc);
            if full {
                let values = &mut buffer[..(end - start) as usize];
                column.values.get_range(u64::from(start), values);
                let low = values.iter().copied().min();
                let high = values.iter().copied().max();
                return Span {
                    values: low.zip(high),
                    missing: false,
                };
            }
            let mut span = Span {
                values: None,
                missing: false,
            };
            for doc in start..end {
                let mut any = false;
                for value in column.values_for_doc(doc) {
                    any = true;
                    span.values = Some(span.values.map_or((value, value), |(low, high)| {
                        (low.min(value), high.max(value))
                    }));
                }
                span.missing |= !any;
            }
            span
        })
        .collect()
}

#[cfg(test)]
mod tests;
