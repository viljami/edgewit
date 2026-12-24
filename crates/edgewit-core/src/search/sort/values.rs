//! The key that the values of a document make, whether they are all of its own or those of some of its objects.

use std::cell::RefCell;

use num_traits::AsPrimitive;
use tantivy::{DocId, SegmentReader};

use super::{Key, SortField, SortKind, best, mode, resolve::single};
use crate::{
    geo::Point,
    search::{
        column::{Columns, Num, points::Points},
        request::SortMode,
    },
};

/// The values a key is made of.
pub(super) trait Values {
    fn numbers(&self) -> impl Iterator<Item = Num>;
    fn texts(&self) -> impl Iterator<Item = String>;
    fn places(&self) -> impl Iterator<Item = Point>;
}

/// Those of one document.
pub(super) struct One<'a> {
    pub columns: &'a Columns,
    pub points: &'a RefCell<Points>,
    pub doc: DocId,
}

/// Those of several documents.
pub(super) struct Several<'a> {
    pub columns: &'a Columns,
    pub points: &'a RefCell<Points>,
    pub docs: &'a [DocId],
}

/// Some of those of one document, a bit for each that counts.
pub(super) struct Chosen<'a> {
    pub of: One<'a>,
    pub chosen: u64,
}

impl Values for One<'_> {
    fn numbers(&self) -> impl Iterator<Item = Num> {
        let flags = self.columns.bools(self.doc);
        let flags = flags.map(|flag| Num::Int(i64::from(flag)));
        self.columns.numbers(self.doc).chain(flags)
    }

    fn texts(&self) -> impl Iterator<Item = String> {
        self.columns.texts(self.doc).into_iter()
    }

    fn places(&self) -> impl Iterator<Item = Point> {
        let places = self.points.borrow_mut().of(self.columns, self.doc);
        places.into_iter()
    }
}

impl Several<'_> {
    fn each(&self) -> impl Iterator<Item = One<'_>> {
        self.docs.iter().map(|&doc| One {
            columns: self.columns,
            points: self.points,
            doc,
        })
    }
}

impl Values for Several<'_> {
    fn numbers(&self) -> impl Iterator<Item = Num> {
        self.each()
            .flat_map(|one| one.numbers().collect::<Vec<_>>())
    }

    fn texts(&self) -> impl Iterator<Item = String> {
        self.each().flat_map(|one| one.columns.texts(one.doc))
    }

    fn places(&self) -> impl Iterator<Item = Point> {
        self.each().flat_map(|one| one.places().collect::<Vec<_>>())
    }
}

impl Chosen<'_> {
    fn only<T>(&self, values: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
        let places = (0..u64::BITS).zip(values);
        places.filter_map(|(place, value)| (self.chosen >> place & 1 == 1).then_some(value))
    }
}

impl Values for Chosen<'_> {
    fn numbers(&self) -> impl Iterator<Item = Num> {
        self.only(self.of.numbers())
    }

    fn texts(&self) -> impl Iterator<Item = String> {
        self.only(self.of.texts())
    }

    fn places(&self) -> impl Iterator<Item = Point> {
        self.only(self.of.places())
    }
}

/// The columns of `field` in a segment, its dates as the sort counts them.
///
/// # Errors
///
/// Any tantivy failure.
pub(super) fn open(field: &SortField, reader: &SegmentReader) -> tantivy::Result<Columns> {
    if !field.is_mapped {
        return Ok(Columns::default());
    }
    let path = &field.spec.field;
    let columns = Columns::open(reader, path)?.masked(field.masks.as_ref(), path);
    match &field.dates {
        Some(dates) => Ok(columns.dates(dates.stored, dates.wanted)?),
        None => Ok(columns),
    }
}

/// The key of a document that `field` sorts by `values`; `None` without any.
pub(super) fn key(field: &SortField, values: &impl Values) -> Option<Key> {
    let mode = field.spec.mode.unwrap_or(best(field.spec.descending));
    let decimals = || values.numbers().map(Num::as_f64);
    let wholes = || values.numbers().map(Num::as_i64);
    match field.kind {
        SortKind::Score | SortKind::Doc | SortKind::ShardDoc | SortKind::Index => None,
        SortKind::Keyword | SortKind::Ip => {
            let texts = values.texts();
            let pick = if mode == SortMode::Max {
                texts.max()
            } else {
                texts.min()
            };
            pick.map(|text| Key::Text(Some(text)))
        }
        SortKind::Long => mode::whole(wholes(), mode).map(Key::Long),
        SortKind::Unsigned => {
            mode::unsigned(values.numbers().map(unsigned), mode).map(Key::Unsigned)
        }
        SortKind::Int => mode::whole(wholes(), mode).map(|n| {
            let narrow: i32 = n.as_();
            Key::Long(narrow.into())
        }),
        SortKind::Double => mode::decimal(decimals(), mode).map(Key::Double),
        SortKind::Float => mode::decimal(decimals(), mode).map(|n| Key::Double(single(n))),
        SortKind::Distance => {
            let places: Vec<Point> = values.places().collect();
            let away = field.spec.away.iter();
            let distances =
                away.flat_map(|away| places.iter().flat_map(move |place| away.to(place)));
            mode::decimal(distances, mode).map(Key::Double)
        }
    }
}

/// The value of an `unsigned_long`, which is never below 0.
fn unsigned(number: Num) -> u64 {
    match number {
        Num::Int(n) => n.as_(),
        Num::Big(n) => n,
        Num::Float(n) => n.as_(),
    }
}
