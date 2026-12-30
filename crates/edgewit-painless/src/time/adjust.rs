//! `TemporalAdjusters`.

use super::{
    Field, Time, Unit,
    change::{day_plus, day_with},
    civil::{Civil, days_in, days_of, is_leap, weekday},
};
use crate::fault::Fault;

/// What moves a date, with weekdays from Monday, 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adjuster {
    FirstOfMonth,
    LastOfMonth,
    FirstOfNextMonth,
    FirstOfYear,
    LastOfYear,
    FirstOfNextYear,
    /// The first or a later such weekday of the month, or below 0 one counted from its end.
    InMonth(i64, i64),
    Next(i64),
    NextOrSame(i64),
    Previous(i64),
    PreviousOrSame(i64),
}

impl Adjuster {
    /// The day that it makes of `day`.
    pub(crate) fn of(self, day: i64) -> Result<i64, Fault> {
        let civil = Civil::of(day);
        let now = weekday(day);
        let of_month = |to: i64| day_with(day, Field::DayOfMonth, to);
        let of_year = |to: i64| day_with(day, Field::DayOfYear, to);
        let last = days_of(civil.month, is_leap(civil.year));
        // The days until the weekday `to`, 0 if it is today.
        let ahead = |to: i64| (to - now).rem_euclid(7);
        let back = |to: i64| (now - to).rem_euclid(7);
        let or_week = |days: i64| if days == 0 { 7 } else { days };
        let moved = |days: i64| day_plus(day, days, Unit::Days);
        match self {
            Self::FirstOfMonth => of_month(1),
            Self::LastOfMonth => of_month(last),
            Self::FirstOfNextMonth => day_plus(of_month(1)?, 1, Unit::Months),
            Self::FirstOfYear => of_year(1),
            Self::LastOfYear => of_year(days_in(civil.year)),
            Self::FirstOfNextYear => day_plus(of_year(1)?, 1, Unit::Years),
            Self::InMonth(which, to) if which >= 0 => {
                let first = of_month(1)?;
                let days = (to - weekday(first)).rem_euclid(7) + (which - 1) * 7;
                day_plus(first, days, Unit::Days)
            }
            Self::InMonth(which, to) => {
                let last = of_month(last)?;
                let days = (weekday(last) - to).rem_euclid(7) - (which + 1) * 7;
                day_plus(last, -days, Unit::Days)
            }
            Self::Next(to) => moved(or_week(ahead(to))),
            Self::NextOrSame(to) => moved(ahead(to)),
            Self::Previous(to) => moved(-or_week(back(to))),
            Self::PreviousOrSame(to) => moved(-back(to)),
        }
    }

    /// The field that a value must have for this.
    pub(crate) const fn field(self) -> Field {
        match self {
            Self::FirstOfYear | Self::LastOfYear | Self::FirstOfNextYear => Field::DayOfYear,
            Self::Next(_) | Self::NextOrSame(_) | Self::Previous(_) | Self::PreviousOrSame(_) => {
                Field::DayOfWeek
            }
            _ => Field::DayOfMonth,
        }
    }
}

impl From<Adjuster> for Time {
    fn from(of: Adjuster) -> Self {
        Self::Adjuster(of)
    }
}
