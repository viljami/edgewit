//! PPL's `span(value, step)`: the start of the step that a value is in. Steps are counted from 0, or from 1970: weeks
//! from a Monday, months, quarters and years by the calendar.

use jiff::civil::{Date, DateTime};
use serde_json::{Number, Value};

use super::{Unit, instant::Instant, moment::of_micros, value::Val};

use crate::sql::kind::Kind;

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

    /// How many months the unit has, `None` for one of another length.
    fn months(&self) -> Option<i64> {
        match self.unit? {
            Unit::Month => Some(1),
            Unit::Quarter => Some(3),
            Unit::Year => Some(12),
            _ => None,
        }
    }

    /// The milliseconds from `start`, of a column of the type `kind`, to the start of the next step.
    #[must_use]
    pub fn length_from(&self, kind: &Kind, start: Value) -> Option<f64> {
        let start = Instant::read(kind, start)?;
        let count = self.count();
        let end = match (self.months(), self.unit?) {
            (Some(months), _) => {
                Instant::of_months(start.months().checked_add(count.checked_mul(months)?)?)?
            }
            (None, Unit::Week) => {
                Instant::of_days(start.days().checked_add(count.checked_mul(7)?)?)?
            }
            (None, Unit::Day) => Instant::of_days(start.days().checked_add(count)?)?,
            _ => {
                let size = self.micros()?;
                return Some(num_traits::AsPrimitive::<f64>::as_(size) / 1000.0);
            }
        };
        let length = end.micros().checked_sub(start.micros())?;
        Some(num_traits::AsPrimitive::<f64>::as_(length) / 1000.0)
    }

    /// The microseconds of a step that is shorter than a day.
    fn micros(&self) -> Option<i64> {
        self.count().checked_mul(match self.unit {
            Some(Unit::Hour) => 3_600_000_000,
            Some(Unit::Minute) => 60_000_000,
            Some(Unit::Second) => 1_000_000,
            Some(_) => 1,
            // A number without a unit counts milliseconds.
            None => 1_000,
        })
    }

    fn floor(&self, stamp: DateTime) -> Option<DateTime> {
        let count = self.count();
        let at = Instant::from(stamp);
        let days = at.days();
        if let Some(months) = self.months() {
            let size = count.checked_mul(months)?;
            let start = at.months().div_euclid(size) * size;
            return Instant::of_months(start).map(DateTime::from);
        }
        let whole = |days: i64| Instant::of_days(days).map(DateTime::from);
        let size = match self.unit {
            Some(Unit::Day) => return whole(days.div_euclid(count) * count),
            Some(Unit::Week) => {
                // 1970 starts on a Thursday, three days after a Monday.
                let size = count.checked_mul(7)?;
                return whole((days + 3).div_euclid(size) * size - 3);
            }
            _ => self.micros()?,
        };
        of_micros(at.micros().div_euclid(size) * size)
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
