//! The key of a document that is being written, from its values.

use super::{
    Key, SortField,
    values::{self, Values},
};
use crate::{fields::Indexed, geo::Point, search::column::Num};

/// The values of a document at `path`.
struct Written<'a> {
    path: &'a str,
    values: &'a [(String, Indexed)],
}

impl<'a> Written<'a> {
    fn each(&self) -> impl Iterator<Item = &'a Indexed> {
        let path = self.path;
        let values = self.values.iter();
        values.filter_map(move |(at, value)| (at == path).then_some(value))
    }
}

impl Values for Written<'_> {
    fn numbers(&self) -> impl Iterator<Item = Num> {
        self.each().filter_map(|value| match value {
            Indexed::Long(n) | Indexed::Date(n) | Indexed::Nanos(n) => Some(Num::Int(*n)),
            Indexed::Double(n) => Some(Num::Float(*n)),
            Indexed::Bool(flag) => Some(Num::Int(i64::from(*flag))),
            _ => None,
        })
    }

    fn texts(&self) -> impl Iterator<Item = String> {
        self.each().filter_map(|value| match value {
            Indexed::Keyword(text) | Indexed::Column(text) => Some(text.clone()),
            Indexed::Version(version) => Some(version.key()),
            _ => None,
        })
    }

    fn places(&self) -> impl Iterator<Item = Point> {
        std::iter::empty()
    }
}

/// What a document with `values` sorts by at `field`.
#[must_use]
pub fn key(field: &SortField, values: &[(String, Indexed)]) -> Key {
    let written = Written {
        path: &field.spec.field,
        values,
    };
    values::key(field, &written).unwrap_or_else(|| field.missing.clone())
}
