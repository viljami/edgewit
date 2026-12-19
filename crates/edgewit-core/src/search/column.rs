//! Matching documents by the fast column of one `_fields` path (ADR 0008): numbers, dates, booleans and keyword
//! ranges. A segment's column is scanned once per query; keyword equality uses the term index instead.

use std::{
    cmp::Ordering,
    ops::{Bound, Range, RangeInclusive},
    sync::Arc,
};

use num_traits::AsPrimitive;

use tantivy::{
    DocId, Score, SegmentReader,
    columnar::{Cardinality, Column, DynamicColumn, StrColumn},
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use crate::store::FIELDS;

mod scan;
pub mod spans;

use scan::ColumnScan;

/// A number as a column holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    /// Compares exactly when both are integers, else as `f64`.
    #[must_use]
    pub fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (a, b) => a.as_f64().total_cmp(&b.as_f64()),
        }
    }

    /// The value as `f64`: an integer rounds to the nearest `f64`, ties to even.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Int(n) => n.as_(),
            Self::Float(n) => n,
        }
    }
}

/// What a value must be for its document to match.
#[derive(Debug, Clone, PartialEq)]
pub enum Test {
    /// A number (or a date's epoch milliseconds) within the bounds.
    Between(Bound<Num>, Bound<Num>),
    /// A number equal to one of these.
    AnyOf(Vec<Num>),
    Bool(bool),
    /// A keyword within the bounds, compared by bytes as OpenSearch compares terms.
    Text(Bound<String>, Bound<String>),
    /// Any value at all.
    Exists,
    /// A keyword whose ordinal in this segment's column is in the set (built per segment, as by a pattern).
    Ords(Arc<Ords>),
    /// A `geo_point` within the shape.
    Geo(crate::geo::Shape),
}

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

/// The documents of a segment of `max_doc` documents whose `columns` pass `test`, found lazily a block at a time.
#[must_use]
pub fn scan(columns: Columns, test: Test, max_doc: DocId, boost: Score) -> Box<dyn Scorer> {
    Box::new(ColumnScan::new(columns, test, None, max_doc, boost))
}

/// Documents with a value at `path` (in the JSON field `root`, `_fields` or `_norms`) that passes `test`; every
/// match scores 1.
#[derive(Debug, Clone)]
pub struct ColumnQuery {
    pub root: &'static str,
    pub path: String,
    pub test: Test,
}

impl Query for ColumnQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for ColumnQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let columns = Columns::open_in(reader, self.root, &self.path)?;
        // The spans are kept for `_fields` paths alone, under the path as sorts and aggregations name it.
        let bounds = (self.root == FIELDS)
            .then(|| {
                spans::Bounds::of(&columns, &self.test, |column| {
                    spans::spans(reader, &self.path, column)
                })
            })
            .flatten();
        Ok(Box::new(ColumnScan::new(
            columns,
            self.test.clone(),
            bounds,
            reader.max_doc(),
            boost,
        )))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let matched = matching(reader, self.root, &self.path, &self.test)?.contains(&doc);
        Ok(Explanation::new(
            "a value of the column passes the test",
            if matched { 1.0 } else { 0.0 },
        ))
    }
}

/// The documents of a segment whose value at `path` passes `test`, in order.
fn matching(
    reader: &SegmentReader,
    root: &str,
    path: &str,
    test: &Test,
) -> tantivy::Result<Vec<DocId>> {
    let columns = Columns::open_in(reader, root, path)?;
    if let Some(docs) = columns.by_value(0..reader.max_doc(), test) {
        return Ok(docs);
    }
    Ok((0..reader.max_doc())
        .filter(|&doc| columns.any(doc, test))
        .collect())
}

/// `lower..=upper` as `i64`s, from bounds that are integers; `None` when a bound is not one. The range is empty when
/// no integer lies within.
fn int_range(lower: &Bound<Num>, upper: &Bound<Num>) -> Option<RangeInclusive<i64>> {
    let low = match lower {
        Bound::Unbounded => Some(i64::MIN),
        Bound::Included(Num::Int(n)) => Some(*n),
        Bound::Excluded(Num::Int(n)) => n.checked_add(1),
        _ => return None,
    };
    let high = match upper {
        Bound::Unbounded => Some(i64::MAX),
        Bound::Included(Num::Int(n)) => Some(*n),
        Bound::Excluded(Num::Int(n)) => n.checked_sub(1),
        _ => return None,
    };
    // A bound past the end of `i64` leaves nothing within: an empty range.
    let (low, high) = low.zip(high).unwrap_or((i64::MAX, i64::MIN));
    Some(low..=high)
}

/// `lower..=upper` as `f64`s, ordered as [`Num::compare`] orders them; `None` when no value lies within.
fn float_range(lower: &Bound<Num>, upper: &Bound<Num>) -> Option<RangeInclusive<f64>> {
    let low = match lower {
        Bound::Unbounded => f64::NEG_INFINITY,
        Bound::Included(n) => n.as_f64(),
        Bound::Excluded(n) => n.as_f64().next_up(),
    };
    let high = match upper {
        Bound::Unbounded => f64::INFINITY,
        Bound::Included(n) => n.as_f64(),
        Bound::Excluded(n) => n.as_f64().next_down(),
    };
    (low.total_cmp(&high) != Ordering::Greater).then_some(low..=high)
}

/// Every column of one `_fields` path in a segment: one per value type tantivy stored there.
#[derive(Default)]
pub struct Columns {
    numbers: Vec<NumColumn>,
    bools: Vec<Column<bool>>,
    text: Option<StrColumn>,
}

enum NumColumn {
    I64(Column<i64>),
    U64(Column<u64>),
    F64(Column<f64>),
}

/// The values of one of a document's number columns, without boxing an iterator per document.
enum OneOf<A, B, C> {
    I64(A),
    U64(B),
    F64(C),
}

impl<A, B, C> Iterator for OneOf<A, B, C>
where
    A: Iterator<Item = Num>,
    B: Iterator<Item = Num>,
    C: Iterator<Item = Num>,
{
    type Item = Num;

    fn next(&mut self) -> Option<Num> {
        match self {
            Self::I64(values) => values.next(),
            Self::U64(values) => values.next(),
            Self::F64(values) => values.next(),
        }
    }
}

impl Columns {
    /// The columns of `path` (a dotted path inside `_fields`).
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(reader: &SegmentReader, path: &str) -> tantivy::Result<Self> {
        Self::open_in(reader, FIELDS, path)
    }

    /// The columns of `path` in the JSON field `root`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open_in(reader: &SegmentReader, root: &str, path: &str) -> tantivy::Result<Self> {
        let mut columns = Self {
            numbers: Vec::new(),
            bools: Vec::new(),
            text: None,
        };
        for handle in reader
            .fast_fields()
            .dynamic_column_handles(&format!("{root}.{path}"))?
        {
            match handle.open()? {
                DynamicColumn::I64(column) => columns.numbers.push(NumColumn::I64(column)),
                DynamicColumn::U64(column) => columns.numbers.push(NumColumn::U64(column)),
                DynamicColumn::F64(column) => columns.numbers.push(NumColumn::F64(column)),
                DynamicColumn::Bool(column) => columns.bools.push(column),
                DynamicColumn::Str(column) => columns.text = Some(column),
                _ => {}
            }
        }
        Ok(columns)
    }

    /// The numbers of `doc`.
    pub fn numbers(&self, doc: DocId) -> impl Iterator<Item = Num> + '_ {
        self.numbers.iter().flat_map(move |column| match column {
            NumColumn::I64(column) => OneOf::I64(column.values_for_doc(doc).map(Num::Int)),
            NumColumn::U64(column) => OneOf::U64(
                column
                    .values_for_doc(doc)
                    .map(|n| i64::try_from(n).map_or_else(|_| Num::Float(n.as_()), Num::Int)),
            ),
            NumColumn::F64(column) => OneOf::F64(column.values_for_doc(doc).map(Num::Float)),
        })
    }

    /// The path's only column when it holds whole numbers alone (no floats, booleans or keywords).
    #[must_use]
    pub fn only_i64(&self) -> Option<&Column<i64>> {
        match self.numbers.as_slice() {
            [NumColumn::I64(column)] if self.bools.is_empty() && self.text.is_none() => {
                Some(column)
            }
            _ => None,
        }
    }

    /// The path's keyword column when it holds keywords alone.
    #[must_use]
    pub fn only_text(&self) -> Option<&StrColumn> {
        self.text
            .as_ref()
            .filter(|_| self.numbers.is_empty() && self.bools.is_empty())
    }

    /// The booleans of `doc`.
    pub fn bools(&self, doc: DocId) -> impl Iterator<Item = bool> + '_ {
        self.bools
            .iter()
            .flat_map(move |column| column.values_for_doc(doc))
    }

    /// The keywords of `doc`.
    #[must_use]
    pub fn texts(&self, doc: DocId) -> Vec<String> {
        let Some(column) = &self.text else {
            return Vec::new();
        };
        column
            .term_ords(doc)
            .filter_map(|ord| {
                let mut text = String::new();
                column.ord_to_str(ord, &mut text).ok()?.then_some(text)
            })
            .collect()
    }

    /// The documents in `within` with a number that passes `test`, in order, found through each column's
    /// value-range lookup rather than document by document; `None` when the test or a column needs the
    /// per-document scan.
    #[must_use]
    pub fn by_value(&self, within: Range<DocId>, test: &Test) -> Option<Vec<DocId>> {
        if let Test::Ords(ords) = test {
            return self.by_ord(within, ords);
        }
        let ranges: Vec<(Bound<Num>, Bound<Num>)> = match test {
            Test::Between(lower, upper) => vec![(*lower, *upper)],
            Test::AnyOf(values) => values
                .iter()
                .map(|value| (Bound::Included(*value), Bound::Included(*value)))
                .collect(),
            _ => return None,
        };
        let mut docs = Vec::new();
        let mut found = Vec::new();
        for column in &self.numbers {
            for (lower, upper) in &ranges {
                match column {
                    NumColumn::I64(column) => {
                        let range = int_range(lower, upper)?;
                        // Within the column's own values: the codecs do not expect bounds far outside them.
                        let low = (*range.start()).max(column.min_value());
                        let high = (*range.end()).min(column.max_value());
                        if low <= high {
                            column.get_docids_for_value_range(
                                low..=high,
                                within.clone(),
                                &mut found,
                            );
                        }
                    }
                    NumColumn::F64(column) => {
                        if let Some(range) = float_range(lower, upper) {
                            let low = if range.start().total_cmp(&column.min_value()).is_lt() {
                                column.min_value()
                            } else {
                                *range.start()
                            };
                            let high = if range.end().total_cmp(&column.max_value()).is_gt() {
                                column.max_value()
                            } else {
                                *range.end()
                            };
                            if low.total_cmp(&high).is_le() {
                                column.get_docids_for_value_range(
                                    low..=high,
                                    within.clone(),
                                    &mut found,
                                );
                            }
                        }
                    }
                    NumColumn::U64(_) => return None,
                }
                docs.append(&mut found);
            }
        }
        docs.sort_unstable();
        docs.dedup();
        Some(docs)
    }

    /// The documents in `within` whose keyword ordinal is in `ords`, read a block at a time; `None` when a
    /// document may hold several keywords.
    fn by_ord(&self, within: Range<DocId>, ords: &Ords) -> Option<Vec<DocId>> {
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

    /// Whether a value of `doc` passes `test`.
    #[must_use]
    pub fn any(&self, doc: DocId, test: &Test) -> bool {
        match test {
            Test::Between(lower, upper) => self.numbers(doc).any(|n| within(n, lower, upper)),
            Test::AnyOf(wanted) => self
                .numbers(doc)
                .any(|n| wanted.iter().any(|w| n.compare(*w) == Ordering::Equal)),
            Test::Bool(wanted) => self.bools(doc).any(|b| b == *wanted),
            Test::Text(lower, upper) => self.texts(doc).iter().any(|text| {
                above(text.as_str(), lower.as_ref().map(String::as_str), Ord::cmp)
                    && below(text.as_str(), upper.as_ref().map(String::as_str), Ord::cmp)
            }),
            Test::Geo(shape) => self.texts(doc).iter().any(|text| {
                crate::geo::Point::from_indexed(text).is_some_and(|point| shape.contains(&point))
            }),
            Test::Ords(ords) => self
                .text
                .as_ref()
                .is_some_and(|column| column.term_ords(doc).any(|ord| ords.contains(ord))),
            Test::Exists => {
                self.numbers(doc).next().is_some()
                    || self.bools(doc).next().is_some()
                    || self
                        .text
                        .as_ref()
                        .is_some_and(|column| column.term_ords(doc).next().is_some())
            }
        }
    }
}

fn within(n: Num, lower: &Bound<Num>, upper: &Bound<Num>) -> bool {
    above(n, lower.as_ref().map(|b| *b), Num::compare)
        && below(n, upper.as_ref().map(|b| *b), Num::compare)
}

fn above<T: Copy>(value: T, lower: Bound<T>, cmp: impl Fn(T, T) -> Ordering) -> bool {
    match lower {
        Bound::Unbounded => true,
        Bound::Included(bound) => cmp(value, bound) != Ordering::Less,
        Bound::Excluded(bound) => cmp(value, bound) == Ordering::Greater,
    }
}

fn below<T: Copy>(value: T, upper: Bound<T>, cmp: impl Fn(T, T) -> Ordering) -> bool {
    match upper {
        Bound::Unbounded => true,
        Bound::Included(bound) => cmp(value, bound) != Ordering::Greater,
        Bound::Excluded(bound) => cmp(value, bound) == Ordering::Less,
    }
}

#[cfg(test)]
mod tests;
