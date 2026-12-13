//! Matching documents by the fast column of one `_fields` path (ADR 0008): numbers, dates, booleans and keyword
//! ranges. A segment's column is scanned once per query; keyword equality uses the term index instead.

use std::{cmp::Ordering, ops::Bound};

use num_traits::AsPrimitive;

use tantivy::{
    BitSet, DocId, Score, SegmentReader,
    columnar::{Column, DynamicColumn, StrColumn},
    query::{BitSetDocSet, ConstScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use crate::store::FIELDS;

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
        let mut matches = BitSet::with_max_value(reader.max_doc());
        for doc in matching(reader, self.root, &self.path, &self.test)? {
            matches.insert(doc);
        }
        Ok(Box::new(ConstScorer::new(
            BitSetDocSet::from(matches),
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
    Ok((0..reader.max_doc())
        .filter(|&doc| columns.any(doc, test))
        .collect())
}

/// Every column of one `_fields` path in a segment: one per value type tantivy stored there.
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

    fn any(&self, doc: DocId, test: &Test) -> bool {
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
