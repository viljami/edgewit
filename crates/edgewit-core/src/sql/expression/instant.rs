//! A date with a time, as a column has it, by its distance from 1970 (ADR 0414).

use jiff::civil::{Date, DateTime};
use serde_json::Value;

use super::{
    moment::{DAYS_TO_EPOCH, day_number, day_numbered, micros, of_micros},
    value::Val,
};
use crate::sql::kind::Kind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instant(DateTime);

impl From<DateTime> for Instant {
    fn from(stamp: DateTime) -> Self {
        Self(stamp)
    }
}

impl From<Instant> for DateTime {
    fn from(instant: Instant) -> Self {
        instant.0
    }
}

impl Instant {
    /// The time that `value` is in a column of the type `kind`, a date's being midnight.
    #[must_use]
    pub fn read(kind: &Kind, value: Value) -> Option<Self> {
        match Val::read(kind, value) {
            Val::Stamp(stamp) => Some(Self(stamp)),
            Val::Date(date) => Some(Self(date.at(0, 0, 0, 0))),
            _ => None,
        }
    }

    #[must_use]
    pub fn of_micros(micros: i64) -> Option<Self> {
        of_micros(micros).map(Self)
    }

    #[must_use]
    pub fn of_days(days: i64) -> Option<Self> {
        let date = day_numbered(days.checked_add(DAYS_TO_EPOCH)?)?;
        Some(Self(date.at(0, 0, 0, 0)))
    }

    /// The start of the month that comes so many after January 1970.
    #[must_use]
    pub fn of_months(months: i64) -> Option<Self> {
        let year = i16::try_from(1970 + months.div_euclid(12)).ok()?;
        let month = i8::try_from(months.rem_euclid(12) + 1).ok()?;
        Some(Self(Date::new(year, month, 1).ok()?.at(0, 0, 0, 0)))
    }

    #[must_use]
    pub fn micros(self) -> i64 {
        micros(self.0)
    }

    #[must_use]
    pub fn days(self) -> i64 {
        day_number(self.0.date()) - DAYS_TO_EPOCH
    }

    #[must_use]
    pub fn months(self) -> i64 {
        (i64::from(self.0.year()) - 1970) * 12 + i64::from(self.0.month()) - 1
    }

    /// The time as a column of the type `timestamp` has it.
    #[must_use]
    pub fn json(self) -> Value {
        Val::Stamp(self.0).json(&Kind::TIMESTAMP)
    }
}

#[cfg(test)]
mod tests;
