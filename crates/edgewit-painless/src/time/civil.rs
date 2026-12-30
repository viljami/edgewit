//! The calendar: days since 1970-01-01 as years, months and days.

use super::{Field, invalid};
use crate::fault::Fault;

pub(crate) const MONTHS: [&str; 12] = [
    "JANUARY",
    "FEBRUARY",
    "MARCH",
    "APRIL",
    "MAY",
    "JUNE",
    "JULY",
    "AUGUST",
    "SEPTEMBER",
    "OCTOBER",
    "NOVEMBER",
    "DECEMBER",
];

/// The days of 400 years, after which the calendar repeats.
const ERA: i64 = 146_097;
/// The days from 0000-03-01 to 1970-01-01.
const EPOCH: i64 = 719_468;

/// A date in its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Civil {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

pub(crate) const fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub(crate) const fn days_in(year: i64) -> i64 {
    if is_leap(year) { 366 } else { 365 }
}

/// The days of `month` in a leap year or another one.
pub(crate) const fn days_of(month: i64, is_leap: bool) -> i64 {
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day on which `month` starts in a leap year or another one.
pub(crate) fn first_day(month: i64, is_leap: bool) -> i64 {
    (1..month).map(|month| days_of(month, is_leap)).sum::<i64>() + 1
}

impl Civil {
    /// The parts of the day `day` since 1970-01-01.
    pub(crate) fn of(day: i64) -> Self {
        let day = day + EPOCH;
        let (era, of_era) = (day.div_euclid(ERA), day.rem_euclid(ERA));
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        // From March, 0.
        let month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        Self {
            year: year + era * 400 + i64::from(month <= 2),
            month,
            day,
        }
    }

    /// A date whose parts a script gives.
    pub(crate) fn checked(year: i64, month: i64, day: i64) -> Result<Self, Fault> {
        Field::Year.check(year)?;
        Field::MonthOfYear.check(month)?;
        Field::DayOfMonth.check(day)?;
        if day > days_of(month, is_leap(year)) {
            return Err(invalid(if day == 29 {
                format!("Invalid date 'February 29' as '{year}' is not a leap year")
            } else {
                format!("Invalid date '{} {day}'", month_name(month))
            }));
        }
        Ok(Self { year, month, day })
    }

    /// The date, or the last day of its month if that is shorter.
    pub(crate) fn fitted(year: i64, month: i64, day: i64) -> Result<Self, Fault> {
        Field::Year.check(year)?;
        let day = day.min(days_of(month, is_leap(year)));
        Ok(Self { year, month, day })
    }

    /// Since 1970-01-01.
    pub(crate) const fn days(self) -> i64 {
        let year = if self.month <= 2 {
            self.year - 1
        } else {
            self.year
        };
        let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
        let month = if self.month > 2 {
            self.month - 3
        } else {
            self.month + 9
        };
        let of_year = (153 * month + 2) / 5 + self.day - 1;
        era * ERA + of_era * 365 + of_era / 4 - of_era / 100 + of_year - EPOCH
    }

    pub(crate) fn day_of_year(self) -> i64 {
        first_day(self.month, is_leap(self.year)) + self.day - 1
    }

    /// Months since the year 0.
    pub(crate) const fn months(self) -> i64 {
        self.year * 12 + self.month - 1
    }
}

/// The day `of_year` of `year`.
pub(crate) fn of_year(year: i64, of_year: i64) -> Result<i64, Fault> {
    Field::Year.check(year)?;
    Field::DayOfYear.check(of_year)?;
    if of_year > days_in(year) {
        let why = format!("Invalid date 'DayOfYear 366' as '{year}' is not a leap year");
        return Err(invalid(why));
    }
    let first = Civil {
        year,
        month: 1,
        day: 1,
    };
    Ok(first.days() + of_year - 1)
}

/// The weekday of `day`, from Monday, 1.
pub(crate) const fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7) + 1
}

/// The week of `day` and the year that it belongs to, as ISO 8601 counts them.
pub(crate) fn week(day: i64) -> (i64, i64) {
    // Its Thursday says which year a week belongs to.
    let thursday = day - weekday(day) + 4;
    let civil = Civil::of(thursday);
    (civil.year, (civil.day_of_year() - 1) / 7 + 1)
}

pub(crate) fn month_name(month: i64) -> &'static str {
    let at = usize::try_from(month - 1).unwrap_or_default();
    MONTHS.get(at).copied().unwrap_or_default()
}
