//! PPL's `span(value, step)`: the start of the step that a value is in. Steps are counted from 0, or from 1970: weeks
//! from a Monday, months, quarters and years by the calendar.

use jiff::civil::{Date, DateTime};
use serde_json::Number;

use super::{
    Unit,
    moment::{DAYS_TO_EPOCH, day_number, day_numbered, micros, of_micros},
    value::Val,
};

/// How far a step goes: `1h`, or a number without a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub size: Number,
    pub unit: Option<Unit>,
}

impl Step {
    /// The step `text` writes, such as `12h` or `0.5`.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let digits = text
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(text.len());
        let (size, unit) = text.split_at(digits);
        if unit.is_empty() {
            let number = crate::sql::parser::number(size)?;
            return Some(Self {
                size: number.as_number()?.clone(),
                unit: None,
            });
        }
        let count: i64 = size.parse().ok()?;
        let (each, unit) = unit_named(unit)?;
        Some(Self {
            size: count.checked_mul(each)?.into(),
            unit: Some(unit),
        })
    }

    /// Whether the step has no length, which no value can be divided by.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.size.as_f64() == Some(0.0)
    }

    /// The start of the step that `value` is in; `NULL` for what is neither a number nor a time.
    pub(super) fn start(&self, value: &Val) -> Val {
        match value {
            Val::Stamp(stamp) => self.floor(*stamp).into(),
            Val::Date(date) => self.floor(date.at(0, 0, 0, 0)).map(DateTime::date).into(),
            Val::Time(time) => self
                .floor(Date::constant(1970, 1, 1).to_datetime(*time))
                .map(DateTime::time)
                .into(),
            Val::Whole(whole) if self.size.is_i64() => {
                let size = self.count();
                whole
                    .div_euclid(size)
                    .checked_mul(size)
                    .map_or(Val::Null, Val::Whole)
            }
            other => match (other.number(), self.size.as_f64()) {
                (Some(number), Some(size)) => Val::real((number / size).floor() * size),
                _ => Val::Null,
            },
        }
    }

    fn count(&self) -> i64 {
        self.size.as_i64().unwrap_or(1).max(1)
    }

    fn floor(&self, stamp: DateTime) -> Option<DateTime> {
        let count = self.count();
        let days = day_number(stamp.date()) - DAYS_TO_EPOCH;
        let months = match self.unit {
            Some(Unit::Month) => 1,
            Some(Unit::Quarter) => 3,
            Some(Unit::Year) => 12,
            _ => 0,
        };
        if months > 0 {
            let size = count.checked_mul(months)?;
            let month = (i64::from(stamp.year()) - 1970) * 12 + i64::from(stamp.month()) - 1;
            let start = month.div_euclid(size) * size;
            let year = i16::try_from(1970 + start.div_euclid(12)).ok()?;
            let month = i8::try_from(start.rem_euclid(12) + 1).ok()?;
            return Some(Date::new(year, month, 1).ok()?.at(0, 0, 0, 0));
        }
        let whole = |days: i64| Some(day_numbered(days + DAYS_TO_EPOCH)?.at(0, 0, 0, 0));
        let size = match self.unit {
            Some(Unit::Day) => return whole(days.div_euclid(count) * count),
            Some(Unit::Week) => {
                // 1970 starts on a Thursday, three days after a Monday.
                let size = count.checked_mul(7)?;
                return whole((days + 3).div_euclid(size) * size - 3);
            }
            Some(Unit::Hour) => count.checked_mul(3_600_000_000),
            Some(Unit::Minute) => count.checked_mul(60_000_000),
            Some(Unit::Second) => count.checked_mul(1_000_000),
            Some(_) => Some(count),
            // A number without a unit counts milliseconds.
            None => count.checked_mul(1_000),
        }?;
        let micros = micros(stamp);
        of_micros(micros.div_euclid(size) * size)
    }
}

/// The unit that `name` names after a count, and how many of it that is. Only of `m` and `M` does the case tell.
fn unit_named(name: &str) -> Option<(i64, Unit)> {
    if name == "M" {
        return Some((1, Unit::Month));
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "us" => (1, Unit::Microsecond),
        "ms" => (1_000, Unit::Microsecond),
        "cs" => (10_000, Unit::Microsecond),
        "ds" => (100_000, Unit::Microsecond),
        "s" | "sec" | "secs" | "second" | "seconds" => (1, Unit::Second),
        "m" | "min" | "mins" | "minute" | "minutes" => (1, Unit::Minute),
        "h" | "hr" | "hrs" | "hour" | "hours" => (1, Unit::Hour),
        "d" | "day" | "days" => (1, Unit::Day),
        "w" | "week" | "weeks" => (1, Unit::Week),
        "mon" | "month" | "months" => (1, Unit::Month),
        "q" | "qtr" | "qtrs" | "quarter" | "quarters" => (1, Unit::Quarter),
        "y" | "yr" | "yrs" | "year" | "years" => (1, Unit::Year),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
