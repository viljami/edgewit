//! Matching documents by the ordinals of their keywords: a segment numbers its texts in order, so a range of texts is a
//! range of numbers, and no text is read.

use std::ops::{Bound, Range};

use tantivy::{
    DocId, SegmentReader,
    columnar::{Cardinality, DynamicColumn, TermOrdHit},
};

use super::{Columns, Keywords, Test};
use crate::store::NORMS;

/// A set of keyword ordinals of one segment's column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ords(Vec<u64>);

impl Ords {
    pub fn insert(&mut self, ord: u64) {
        let (word, bit) = (usize::try_from(ord / 64).unwrap_or(usize::MAX), ord % 64);
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << bit;
    }

    #[must_use]
    pub fn contains(&self, ord: u64) -> bool {
        usize::try_from(ord / 64)
            .ok()
            .and_then(|word| self.0.get(word))
            .is_some_and(|bits| bits & (1 << (ord % 64)) != 0)
    }
}

/// The ordinal of the first text of `column` that is `bound` or comes after it: how many texts there are when none does.
/// `None` when the column cannot be read.
#[must_use]
pub fn ord_from(column: &Keywords, bound: &str) -> Option<u64> {
    let count = u64::try_from(column.num_terms()).ok()?;
    match column.dictionary().term_ord_or_next(bound) {
        // Past the last text, the next is none of the column's.
        Ok(TermOrdHit::Exact(ord) | TermOrdHit::Next(ord)) => Some(ord.min(count)),
        Err(_) => None,
    }
}

/// The column at `path` of a `keyword` field that has no terms, or of a `version`, which is not among `_fields`.
///
/// # Errors
///
/// Any tantivy failure.
pub(super) fn without_terms(
    reader: &SegmentReader,
    path: &str,
) -> tantivy::Result<Option<Keywords>> {
    let columns = reader.fast_fields();
    for handle in columns.dynamic_column_handles(&format!("{NORMS}.{path}"))? {
        if let DynamicColumn::Str(column) = handle.open()? {
            return Ok(Some(column.into()));
        }
    }
    Ok(None)
}

/// The ordinals of the texts within the bounds.
fn ords_within(
    column: &Keywords,
    lower: &Bound<String>,
    upper: &Bound<String>,
) -> Option<Range<u64>> {
    // The first text after `bound` is the first from the next string on.
    let after = |bound: &String| ord_from(column, &format!("{bound}\0"));
    let start = match lower {
        Bound::Unbounded => 0,
        Bound::Included(bound) => ord_from(column, bound)?,
        Bound::Excluded(bound) => after(bound)?,
    };
    let end = match upper {
        Bound::Unbounded => u64::try_from(column.num_terms()).ok()?,
        Bound::Included(bound) => after(bound)?,
        Bound::Excluded(bound) => ord_from(column, bound)?,
    };
    Some(start..end)
}

/// `test` as the segment of `columns` can check it fastest.
pub(super) fn in_segment(columns: &Columns, test: Test) -> Test {
    let (Test::Text(lower, upper), Some(column)) = (&test, &columns.text) else {
        return test;
    };
    ords_within(column, lower, upper).map_or(test, Test::OrdsFrom)
}

impl Columns {
    /// The documents in `within` whose keyword ordinal is in `ords`, read a block at a time; `None` when a
    /// document may hold several keywords.
    pub(super) fn by_ord(&self, within: Range<DocId>, ords: &Ords) -> Option<Vec<DocId>> {
        let column = self.only_text()?.ords();
        if column.get_cardinality() == Cardinality::Multivalued {
            return None;
        }
        let docs: Vec<DocId> = within.collect();
        let mut found = vec![None; docs.len()];
        column.first_vals(&docs, &mut found);
        Some(
            docs.into_iter()
                .zip(found)
                .filter_map(|(doc, ord)| ord.filter(|ord| ords.contains(*ord)).map(|_| doc))
                .collect(),
        )
    }

    /// The documents in `within` with a keyword whose ordinal is in `ords`, in order.
    pub(super) fn by_ords_from(&self, within: Range<DocId>, ords: &Range<u64>) -> Vec<DocId> {
        let mut docs = Vec::new();
        if let (Some(column), false) = (&self.text, ords.is_empty()) {
            let ords = ords.start..=ords.end - 1;
            column
                .ords()
                .get_docids_for_value_range(ords, within, &mut docs);
            docs.sort_unstable();
            docs.dedup();
        }
        docs
    }
}

#[cfg(test)]
mod tests;
