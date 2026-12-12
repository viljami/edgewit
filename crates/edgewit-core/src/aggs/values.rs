//! The values an aggregation reads from a document's `_fields` columns, typed by the field's mapping, and how they
//! show as text (`key_as_string`, `value_as_string`).

use std::cmp::Ordering;

use serde_json::Value;
use tantivy::DocId;

use crate::{
    date_format::{self, Fill},
    date_render, fields,
    mapping::FieldType,
    search::column::{Columns, Num},
};

/// How a field's values read and show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Not mapped (or an object): no values.
    Unmapped,
    Keyword,
    /// `long`, `integer`, `short` and `byte`.
    Integer,
    Double,
    /// A `float`: values at `f32` precision, widened.
    Float,
    Bool,
    /// A date, shown in its format.
    Date(String),
}

impl Typed {
    /// The type of `field`; a date shows in `format` when the aggregation gives one.
    #[must_use]
    pub fn of(field: Option<&FieldType>, format: Option<&str>) -> Self {
        match field {
            Some(FieldType::Keyword) => Self::Keyword,
            Some(FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte) => {
                Self::Integer
            }
            Some(FieldType::Double) => Self::Double,
            Some(FieldType::Float) => Self::Float,
            Some(FieldType::Boolean) => Self::Bool,
            Some(date @ FieldType::Date(_)) => Self::Date(
                format
                    .unwrap_or_else(|| fields::date_format(date))
                    .to_owned(),
            ),
            // `plan` refuses text fields before this.
            Some(FieldType::Object(_) | FieldType::Text(_)) | None => Self::Unmapped,
        }
    }

    /// The values of `doc`.
    #[must_use]
    pub fn values(&self, columns: &Columns, doc: DocId) -> Vec<Val> {
        match self {
            Self::Unmapped => Vec::new(),
            Self::Keyword => columns.texts(doc).into_iter().map(Val::Text).collect(),
            Self::Bool => columns.bools(doc).map(|b| Val::Int(i64::from(b))).collect(),
            Self::Integer | Self::Date(_) => columns
                .numbers(doc)
                .map(|n| match n {
                    Num::Int(n) => Val::Int(n),
                    Num::Float(f) => Val::Float(f),
                })
                .collect(),
            Self::Double | Self::Float => columns
                .numbers(doc)
                .map(|n| Val::Float(n.as_f64()))
                .collect(),
        }
    }

    /// A `missing` value as this field reads it.
    #[must_use]
    pub fn read(&self, value: &Value) -> Option<Val> {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(_) | Value::Bool(_) => value.to_string(),
            _ => return None,
        };
        match self {
            Self::Unmapped | Self::Keyword => Some(Val::Text(text)),
            Self::Bool => match text.as_str() {
                "true" => Some(Val::Int(1)),
                "false" => Some(Val::Int(0)),
                _ => None,
            },
            Self::Integer => text.parse().ok().map(Val::Int),
            Self::Double | Self::Float => text.parse().ok().map(Val::Float),
            Self::Date(format) => date_format::parse(format, &text, Fill::Start).map(Val::Int),
        }
    }

    /// A number as text, as OpenSearch's `DocValueFormat` shows it: a date in its format, a boolean as `true` or
    /// `false`; `None` for plain numbers.
    #[must_use]
    pub fn text(&self, value: f64) -> Option<String> {
        match self {
            Self::Date(format) => Some(date_render::render(format, to_i64(value))),
            Self::Bool => Some((value != 0.0).to_string()),
            _ => None,
        }
    }
}

/// One value of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i64),
    Float(f64),
    Text(String),
}

impl Val {
    /// The value as a number; keywords have none.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Int(n) => Some(to_f64(*n)),
            Self::Float(f) => Some(*f),
            Self::Text(_) => None,
        }
    }

    /// The value as a bucket key.
    #[must_use]
    pub fn key(&self) -> Key {
        match self {
            Self::Int(n) => Key::Long(*n),
            Self::Float(f) => Key::Double(*f),
            Self::Text(text) => Key::Text(text.clone()),
        }
    }
}

/// A bucket key: ordered numerically, keywords by their bytes.
#[derive(Debug, Clone)]
pub enum Key {
    Long(i64),
    Double(f64),
    Text(String),
}

impl Key {
    fn rank(&self) -> u8 {
        match self {
            Self::Long(_) | Self::Double(_) => 0,
            Self::Text(_) => 1,
        }
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Long(a), Self::Long(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => a.as_bytes().cmp(b.as_bytes()),
            (Self::Double(a), Self::Double(b)) => a.total_cmp(b),
            (Self::Long(a), Self::Double(b)) => to_f64(*a).total_cmp(b),
            (Self::Double(a), Self::Long(b)) => a.total_cmp(&to_f64(*b)),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

/// An `i64` as the nearest `f64`, as Java's `(double)` widening gives it: the high half is exact, and adding the
/// low half rounds once.
#[must_use]
pub fn to_f64(n: i64) -> f64 {
    const HALF: i64 = 1 << 32;
    let high = i32::try_from(n.div_euclid(HALF)).unwrap_or(0);
    let low = u32::try_from(n.rem_euclid(HALF)).unwrap_or(0);
    f64::from(high) * 4_294_967_296.0 + f64::from(low)
}

/// An `f64` rounded toward negative infinity, as an `i64` (saturating).
#[must_use]
pub fn to_i64(value: f64) -> i64 {
    let floor = value.floor();
    if floor >= 9.223_372_036_854_775e18 {
        return i64::MAX;
    }
    if floor <= -9.223_372_036_854_775e18 {
        return i64::MIN;
    }
    format!("{floor:.0}").parse().unwrap_or(0)
}

#[cfg(test)]
mod tests;
