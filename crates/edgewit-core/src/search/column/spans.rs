//! The lowest and highest value of every 1024 documents of a segment's whole-number column, and whether one of them
//! lacks a value: enough to skip a block that cannot hold a wanted value. Aggregations use spans of [`FINE`]
//! documents, to put a whole span in one bucket: documents written by concurrent `_bulk` requests alternate every
//! batch, so a longer span often reaches into another time.
//!
//! Computed the first time a segment's column asks, then kept: a segment never changes once written.

use std::{
    collections::BTreeMap,
    ops::RangeInclusive,
    sync::{Arc, Mutex, PoisonError},
};

use tantivy::{
    DocId, SegmentReader,
    columnar::{Cardinality, Column},
    index::SegmentId,
};

/// Documents per block.
pub const BLOCK: DocId = 1024;

/// Documents per span of [`fine`].
pub const FINE: DocId = 128;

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

/// The spans of `column`, the column of `path` in the segment `reader`, one per [`BLOCK`] documents, cached.
#[must_use]
pub fn spans(reader: &SegmentReader, path: &str, column: &Column<i64>) -> Arc<Vec<Span>> {
    cached(reader, path, column, BLOCK)
}

/// The spans of `column`, the column of `path` in the segment `reader`, one per [`FINE`] documents, cached.
#[must_use]
pub fn fine(reader: &SegmentReader, path: &str, column: &Column<i64>) -> Arc<Vec<Span>> {
    cached(reader, path, column, FINE)
}

fn cached(reader: &SegmentReader, path: &str, column: &Column<i64>, size: DocId) -> Arc<Vec<Span>> {
    type Cache = BTreeMap<(SegmentId, String, DocId), Arc<Vec<Span>>>;
    static CACHE: Mutex<Cache> = Mutex::new(BTreeMap::new());
    let key = (reader.segment_id(), path.to_owned(), size);
    if let Some(found) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Arc::clone(found);
    }
    let built = Arc::new(measure_by(column, reader.max_doc(), size));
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
    measure_by(column, max_doc, BLOCK)
}

/// The span of every `size` documents of `max_doc` in `column`.
#[must_use]
pub fn measure_by(column: &Column<i64>, max_doc: DocId, size: DocId) -> Vec<Span> {
    let full = column.get_cardinality() == Cardinality::Full && column.num_docs() >= max_doc;
    let mut buffer = vec![0_i64; size as usize];
    (0..max_doc)
        .step_by(size as usize)
        .map(|start| {
            let end = start.saturating_add(size).min(max_doc);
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

/// Which blocks of a segment a test on whole numbers can match, from the column's spans: a block whose values all
/// fall outside every range is skipped unread, and one whose values all fall inside a range matches whole.
pub struct Bounds {
    spans: Arc<Vec<Span>>,
    ranges: Vec<RangeInclusive<i64>>,
}

impl Bounds {
    /// The bounds of `test` over `columns`, whose spans `spans` gives; `None` unless the path holds whole numbers
    /// alone and the test takes whole-number ranges.
    pub fn of(
        columns: &super::Columns,
        test: &super::Test,
        spans: impl FnOnce(&Column<i64>) -> Arc<Vec<Span>>,
    ) -> Option<Self> {
        let column = columns.only_i64()?;
        let ranges = match test {
            super::Test::Between(lower, upper) => {
                let range = super::whole_range(lower, upper)?;
                super::clip(range, i64::MIN, i64::MAX).into_iter().collect()
            }
            super::Test::AnyOf(values) => values
                .iter()
                .map(|value| match value {
                    super::Num::Int(n) => Some(*n..=*n),
                    super::Num::Big(_) | super::Num::Float(_) => None,
                })
                .collect::<Option<_>>()?,
            _ => return None,
        };
        Some(Self {
            spans: spans(column),
            ranges,
        })
    }

    fn reachable(&self, span: &Span) -> bool {
        span.values.is_some_and(|(low, high)| {
            self.ranges
                .iter()
                .any(|range| low <= *range.end() && high >= *range.start())
        })
    }

    /// The first document at or after `start` in a block that may hold a match; past the spans when none does.
    #[must_use]
    pub fn next_candidate(&self, start: DocId) -> DocId {
        let first = usize::try_from(start / BLOCK).unwrap_or(usize::MAX);
        match self
            .spans
            .iter()
            .skip(first)
            .position(|span| self.reachable(span))
        {
            Some(0) => start,
            Some(skipped) => DocId::try_from(first + skipped)
                .map_or(DocId::MAX, |block| block.saturating_mul(BLOCK)),
            None => DocId::MAX,
        }
    }

    /// The end of the block holding `doc` when every document of it matches.
    #[must_use]
    pub fn whole(&self, doc: DocId) -> Option<DocId> {
        let span = self.spans.get(usize::try_from(doc / BLOCK).ok()?)?;
        let (low, high) = span.values?;
        (!span.missing
            && self
                .ranges
                .iter()
                .any(|range| *range.start() <= low && high <= *range.end()))
        .then(|| (doc / BLOCK + 1).saturating_mul(BLOCK))
    }
}

#[cfg(test)]
mod tests;
