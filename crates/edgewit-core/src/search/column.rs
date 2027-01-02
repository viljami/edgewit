//! Matching documents by the fast column of one `_fields` path (ADR 0008): numbers, dates, booleans and keyword
//! ranges. A segment's column is scanned once per query; keyword equality uses the term index instead.

use std::{
    cmp::Ordering,
    ops::{Bound, Range, RangeInclusive},
    sync::Arc,
};

use edgewit_bitmap::Bitmap;
use tantivy::{
    DocId, Score, SegmentReader,
    columnar::{Column, DynamicColumn},
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use crate::{fields::SEQ_NO, store::FIELDS};

pub mod among;
pub(super) mod cover;
mod dates;
pub mod each;
pub(crate) mod kept;
mod keywords;
mod num;
pub mod objects;
pub mod opened;
pub mod points;
mod scan;
pub mod spans;
pub mod texts;
mod words;

pub use keywords::Keywords;
pub use num::Num;
use scan::ColumnScan;
pub use texts::Ords;

/// What a value must be for its document to match.
#[derive(Debug, Clone, PartialEq)]
pub enum Test {
    /// A number (or a date's epoch milliseconds) within the bounds.
    Between(Bound<Num>, Bound<Num>),
    /// A number equal to one of these.
    AnyOf(Vec<Num>),
    /// A whole number in this set.
    In(Arc<Bitmap>),
    Bool(bool),
    /// A keyword within the bounds, compared by bytes as OpenSearch compares terms.
    Text(Bound<String>, Bound<String>),
    /// Any value at all.
    Exists,
    /// A keyword whose ordinal in this segment's column is in the set (built per segment, as by a pattern).
    Ords(Arc<Ords>),
    /// A keyword whose ordinal in this segment's column is one of these: what a [`Text`](Self::Text) becomes.
    OrdsFrom(Range<u64>),
    /// A `geo_point` within the shape.
    Geo(crate::geo::Shape),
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
    let test = &texts::in_segment(&columns, test.clone());
    if let Some(docs) = columns.by_value(0..reader.max_doc(), test) {
        return Ok(docs);
    }
    Ok((0..reader.max_doc())
        .filter(|&doc| columns.any(doc, test))
        .collect())
}

/// The first and the last whole number within the bounds; `None` when a bound is not one. The first is above the last
/// when no whole number lies within.
fn whole_range(lower: &Bound<Num>, upper: &Bound<Num>) -> Option<(i128, i128)> {
    let whole = |number: &Num| match number {
        Num::Int(n) => Some(i128::from(*n)),
        Num::Big(n) => Some(i128::from(*n)),
        Num::Float(_) => None,
    };
    let low = match lower {
        Bound::Unbounded => i128::MIN,
        Bound::Included(n) => whole(n)?,
        Bound::Excluded(n) => whole(n)? + 1,
    };
    let high = match upper {
        Bound::Unbounded => i128::MAX,
        Bound::Included(n) => whole(n)?,
        Bound::Excluded(n) => whole(n)? - 1,
    };
    Some((low, high))
}

/// The part of the whole numbers `low` to `high` from `min` to `max`; `None` when there is none.
fn clip<T>((low, high): (i128, i128), min: T, max: T) -> Option<RangeInclusive<T>>
where
    T: Into<i128> + TryFrom<i128>,
{
    let (low, high) = (low.max(min.into()), high.min(max.into()));
    if low > high {
        return None;
    }
    Some(T::try_from(low).ok()?..=T::try_from(high).ok()?)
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
    pub(super) text: Option<Keywords>,
    /// Masks the texts (see [`cover`]).
    cover: Option<Box<cover::Cover>>,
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
    /// The columns of `path` (a dotted path inside `_fields`). Those of a `text` field are its words.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(reader: &SegmentReader, path: &str) -> tantivy::Result<Self> {
        let mut columns = Self::open_in(reader, FIELDS, path)?;
        if columns.is_empty() {
            columns.text = words::column(reader, path)?.map(Keywords::from);
        }
        Ok(columns)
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
            cover: None,
        };
        let name = if path == SEQ_NO {
            SEQ_NO.to_owned()
        } else {
            format!("{root}.{path}")
        };
        for column in opened::columns(reader, &name)?.iter().cloned() {
            match column {
                DynamicColumn::I64(column) => columns.numbers.push(NumColumn::I64(column)),
                DynamicColumn::U64(column) => columns.numbers.push(NumColumn::U64(column)),
                DynamicColumn::F64(column) => columns.numbers.push(NumColumn::F64(column)),
                DynamicColumn::Bool(column) => columns.bools.push(column),
                DynamicColumn::Str(column) => columns.text = Some(column.into()),
                _ => {}
            }
        }
        // Beside words, a column of `NORMS` has those that order the documents.
        if root == FIELDS && (columns.is_empty() || columns.only_text().is_some()) {
            columns.text = texts::without_terms(reader, path)?.or(columns.text);
        }
        Ok(columns)
    }

    /// Whether no document has a value.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty() && self.bools.is_empty() && self.text.is_none()
    }

    /// The numbers of `doc`.
    pub fn numbers(&self, doc: DocId) -> impl Iterator<Item = Num> + '_ {
        self.numbers.iter().flat_map(move |column| match column {
            NumColumn::I64(column) => OneOf::I64(column.values_for_doc(doc).map(Num::Int)),
            NumColumn::U64(column) => OneOf::U64(column.values_for_doc(doc).map(Num::of)),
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

    /// The path's keyword column when it holds keywords alone, as they are: none when they are masked.
    #[must_use]
    pub fn only_text(&self) -> Option<&Keywords> {
        self.text
            .as_ref()
            .filter(|_| self.cover.is_none())
            .filter(|_| self.numbers.is_empty() && self.bools.is_empty())
    }

    /// The booleans of `doc`.
    pub fn bools(&self, doc: DocId) -> impl Iterator<Item = bool> + '_ {
        self.bools
            .iter()
            .flat_map(move |column| column.values_for_doc(doc))
    }

    /// The keywords of `doc`, as the user may see them.
    #[must_use]
    pub fn texts(&self, doc: DocId) -> Vec<String> {
        let Some(column) = &self.text else {
            return Vec::new();
        };
        column
            .term_ords(doc)
            .filter_map(|ord| match &self.cover {
                Some(cover) => cover.text(column, ord),
                None => text_of(column, ord),
            })
            .collect()
    }

    /// The documents in `within` with a number that passes `test`, in order, found through each column's
    /// value-range lookup rather than document by document; `None` when the test or a column needs the
    /// per-document scan.
    #[must_use]
    pub fn by_value(&self, within: Range<DocId>, test: &Test) -> Option<Vec<DocId>> {
        match test {
            Test::Ords(ords) => return self.by_ord(within, ords),
            Test::OrdsFrom(ords) => return Some(self.by_ords_from(within, ords)),
            _ => {}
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
                    // Within the column's own values: the codecs do not expect bounds far outside them.
                    NumColumn::I64(column) => {
                        let (min, max) = (column.min_value(), column.max_value());
                        if let Some(range) = clip(whole_range(lower, upper)?, min, max) {
                            column.get_docids_for_value_range(range, within.clone(), &mut found);
                        }
                    }
                    NumColumn::U64(column) => {
                        let (min, max) = (column.min_value(), column.max_value());
                        if let Some(range) = clip(whole_range(lower, upper)?, min, max) {
                            column.get_docids_for_value_range(range, within.clone(), &mut found);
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
                }
                docs.append(&mut found);
            }
        }
        docs.sort_unstable();
        docs.dedup();
        Some(docs)
    }

    /// Whether a value of `doc` passes `test`.
    #[must_use]
    pub fn any(&self, doc: DocId, test: &Test) -> bool {
        match test {
            Test::Between(..) | Test::AnyOf(_) | Test::In(_) => {
                self.numbers(doc).any(|n| passes(n, test))
            }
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
            Test::OrdsFrom(ords) => self
                .text
                .as_ref()
                .is_some_and(|column| column.term_ords(doc).any(|ord| ords.contains(&ord))),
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

/// The text of the ordinal `ord`.
fn text_of(column: &Keywords, ord: u64) -> Option<String> {
    let mut text = String::new();
    column.ord_to_str(ord, &mut text).ok()?.then_some(text)
}

/// Whether the number `n` passes `test`.
fn passes(n: Num, test: &Test) -> bool {
    match test {
        Test::Between(lower, upper) => within(n, lower, upper),
        Test::AnyOf(wanted) => wanted.iter().any(|w| n.compare(*w) == Ordering::Equal),
        Test::In(wanted) => matches!(n, Num::Int(n) if wanted.contains(n)),
        _ => false,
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
pub(super) mod tests;
