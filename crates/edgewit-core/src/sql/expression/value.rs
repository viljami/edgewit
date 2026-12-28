//! The values an expression computes with, read from a row's JSON and written back to it.

use std::cmp::Ordering;

use jiff::civil::{Date, DateTime, Time};
use serde_json::{Number, Value};

use super::Unit;
use crate::{aggs::render::java_double, breaker, java_hash, mapping::FieldType, sql::kind::Kind};

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    Whole(i64),
    Real(f64),
    Text(String),
    Date(Date),
    Time(Time),
    Stamp(DateTime),
    /// `INTERVAL count unit`.
    Interval(i64, Unit),
    /// A point, an object or a list, as the row has it.
    Other(Value),
}

impl From<i64> for Val {
    fn from(whole: i64) -> Self {
        Self::Whole(whole)
    }
}

impl From<bool> for Val {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for Val {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Val {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Vec<Value>> for Val {
    fn from(items: Vec<Value>) -> Self {
        Self::Other(items.into())
    }
}

impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

impl From<Date> for Val {
    fn from(date: Date) -> Self {
        Self::Date(date)
    }
}

impl From<Time> for Val {
    fn from(time: Time) -> Self {
        Self::Time(time)
    }
}

impl From<DateTime> for Val {
    fn from(stamp: DateTime) -> Self {
        Self::Stamp(stamp)
    }
}

impl Val {
    /// The number `real`, `NULL` when it is none.
    pub fn real(real: f64) -> Self {
        if real.is_finite() {
            Self::Real(real)
        } else {
            Self::Null
        }
    }

    /// The value `json` of a row's field of the type `kind`.
    pub fn read(kind: &Kind, json: Value) -> Self {
        match (kind.core(), json) {
            (_, Value::Null) => Self::Null,
            // An expression computes with the first of several values.
            (core, Value::Array(items)) if core != "ARRAY" => {
                let first = items.into_iter().next();
                first.map_or(Self::Null, |first| Self::read(kind, first))
            }
            (_, Value::Bool(value)) => Self::Bool(value),
            ("TIMESTAMP", Value::String(text)) => text.parse::<DateTime>().ok().into(),
            ("DATE", Value::String(text)) => text.parse::<Date>().ok().into(),
            ("TIME", Value::String(text)) => text.parse::<Time>().ok().into(),
            (_, Value::String(text)) => Self::Text(text),
            (_, Value::Number(number)) => match number.as_i64() {
                Some(whole) => Self::Whole(whole),
                None => number.as_f64().map_or(Self::Null, Self::Real),
            },
            (_, other) => Self::Other(other),
        }
    }

    /// The value as a row of a column of the type `kind` has it: a `float` with a float's digits.
    pub fn json(self, kind: &Kind) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(value) => value.into(),
            Self::Whole(whole) | Self::Interval(whole, _) => whole.into(),
            Self::Real(real) if *kind == FieldType::Float => {
                let short = num_traits::AsPrimitive::<f32>::as_(real).to_string();
                short.parse::<f64>().ok().and_then(Number::from_f64).into()
            }
            Self::Real(real) => Number::from_f64(real).into(),
            Self::Text(text) => text.into(),
            Self::Other(value) => value,
            other @ (Self::Date(_) | Self::Time(_) | Self::Stamp(_)) => other.text().into(),
        }
    }

    /// [`Val::json`] as PPL shows it: a whole number of a column of fractions with one.
    pub fn shown(self, kind: &Kind) -> Value {
        match self {
            Self::Whole(_) if kind.rank() > Some(3) => self.number().into(),
            value => value.json(kind),
        }
    }

    /// The value as Java writes it: `1.0E7`, `[1, 2]`.
    pub fn java_text(&self) -> String {
        match self {
            Self::Real(real) => java_double(*real),
            Self::Other(value) => java_hash::shown(value),
            value => value.text(),
        }
    }

    /// The values of a list.
    pub fn items(&self) -> &[Value] {
        match self {
            Self::Other(Value::Array(items)) => items,
            _ => &[],
        }
    }

    /// About how many bytes the value keeps besides itself.
    pub fn size(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Other(value) => breaker::size_of(value),
            _ => 0,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// The number the value is.
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Whole(whole) => Some(num_traits::AsPrimitive::<f64>::as_(*whole)),
            Self::Real(real) => Some(*real),
            _ => None,
        }
    }

    /// The whole number the value is, a fraction cut off.
    pub fn whole(&self) -> Option<i64> {
        match self {
            Self::Whole(whole) => Some(*whole),
            Self::Real(real) => Some(num_traits::AsPrimitive::<i64>::as_(*real)),
            _ => None,
        }
    }

    /// The value as text, a date as `yyyy-MM-dd HH:mm:ss` with the fraction it has.
    pub fn text(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Bool(value) => value.to_string(),
            Self::Whole(whole) | Self::Interval(whole, _) => whole.to_string(),
            Self::Real(_) => self.clone().json(&FieldType::Double.into()).to_string(),
            Self::Text(text) => text.clone(),
            Self::Date(date) => date.to_string(),
            Self::Time(time) => time.to_string(),
            Self::Stamp(stamp) => format!("{} {}", stamp.date(), stamp.time()),
            Self::Other(value) => value.to_string(),
        }
    }

    /// How two values of one type compare, numbers as numbers; `None` with `NULL` or across types.
    pub fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Whole(left), Self::Whole(right)) => Some(left.cmp(right)),
            (Self::Text(left), Self::Text(right)) => Some(left.cmp(right)),
            (Self::Bool(left), Self::Bool(right)) => Some(left.cmp(right)),
            (Self::Date(left), Self::Date(right)) => Some(left.cmp(right)),
            (Self::Time(left), Self::Time(right)) => Some(left.cmp(right)),
            (Self::Stamp(left), Self::Stamp(right)) => Some(left.cmp(right)),
            _ => self.number()?.partial_cmp(&other.number()?),
        }
    }
}

#[cfg(test)]
mod tests;
