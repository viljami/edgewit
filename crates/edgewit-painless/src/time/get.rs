//! What a date or a time has in a field.

use num_traits::AsPrimitive as _;

use super::{
    DAY, Field, Local, SECOND, Time, Zone,
    civil::{Civil, first_day, is_leap, week, weekday},
    unsupported,
};
use crate::{
    fault::{Fault, thrown},
    value::{Value, hash},
};

impl Time {
    /// The day of a value that has a date.
    pub const fn day(&self) -> Option<i64> {
        match self {
            Self::Date(day) => Some(*day),
            Self::Local(local) | Self::Offset(local, _) | Self::Zoned(local, ..) => Some(local.day),
            _ => None,
        }
    }

    /// The nanoseconds since midnight of a value that has a time of day.
    pub const fn clock(&self) -> Option<i64> {
        match self {
            Self::Clock(nanos) => Some(*nanos),
            Self::Local(local) | Self::Offset(local, _) | Self::Zoned(local, ..) => {
                Some(local.nanos)
            }
            _ => None,
        }
    }

    pub(crate) const fn local(&self) -> Option<Local> {
        match self {
            Self::Local(local) | Self::Offset(local, _) | Self::Zoned(local, ..) => Some(*local),
            _ => None,
        }
    }

    pub const fn offset(&self) -> Option<i32> {
        match self {
            Self::Offset(_, offset)
            | Self::Zoned(_, offset, _)
            | Self::Zone(super::Zone::Fixed(offset)) => Some(*offset),
            _ => None,
        }
    }

    /// What it has in `field`, if it has that at all.
    pub(crate) fn has(&self, field: Field) -> Option<i64> {
        if let Self::Instant(at) = self {
            return match field {
                Field::InstantSeconds => Some(at.seconds),
                Field::NanoOfSecond | Field::MicroOfSecond | Field::MilliOfSecond => {
                    of_clock(at.nanos, field)
                }
                _ => None,
            };
        }
        match (self, field) {
            (Self::Weekday(day), Field::DayOfWeek) => return Some(*day),
            (Self::Month(month), Field::MonthOfYear) => return Some(*month),
            (Self::Month(month), Field::QuarterOfYear) => return Some((month - 1) / 3 + 1),
            (_, Field::OffsetSeconds) => return self.offset().map(i64::from),
            (_, Field::InstantSeconds) => {
                return Some(self.local()?.instant(self.offset()?).seconds);
            }
            _ => {}
        }
        if field.is_of_time() {
            of_clock(self.clock()?, field)
        } else {
            of_day(self.day()?, field)
        }
    }

    /// Java's hash of a value, if it has one that does not depend on chance.
    pub(crate) fn hash(&self) -> Option<i32> {
        Some(match self {
            Self::Date(day) => of_date(*day),
            Self::Clock(nanos) => folded(*nanos),
            Self::Local(local) => of_local(*local),
            Self::Offset(local, offset) => of_local(*local) ^ offset,
            Self::Zoned(local, offset, zone) => {
                of_local(*local) ^ offset ^ of_zone(zone).rotate_left(3)
            }
            Self::Zone(zone) => of_zone(zone),
            Self::Instant(at) | Self::Duration(at) => {
                let nanos: i32 = at.nanos.as_();
                folded(at.seconds).wrapping_add(nanos.wrapping_mul(51))
            }
            Self::Period([years, months, days]) => {
                let [years, months, days]: [i32; 3] = [years.as_(), months.as_(), days.as_()];
                let shifted = months.rotate_left(8).wrapping_add(days.rotate_left(16));
                years.wrapping_add(shifted)
            }
            _ => return None,
        })
    }

    /// `getLong(field)`
    pub(crate) fn part(&self, field: Field) -> Result<i64, Fault> {
        self.has(field)
            .ok_or_else(|| unsupported("field", field.shown()))
    }

    /// `get(field)`
    pub(crate) fn small_part(&self, field: Field) -> Result<i64, Fault> {
        let part = self.part(field)?;
        if field == Field::InstantSeconds && matches!(self, Self::Instant(_)) {
            return Err(unsupported("field", field.shown()));
        }
        if field.is_long() {
            let why = format!(
                "Invalid field '{}' for get() method, use getLong() instead",
                field.shown()
            );
            return Err(thrown("UnsupportedTemporalTypeException", why));
        }
        Ok(part)
    }
}

/// `Long.hashCode`
fn folded(of: i64) -> i32 {
    (of ^ (of.cast_unsigned() >> 32).cast_signed()).as_()
}

fn of_date(day: i64) -> i32 {
    let Civil { year, month, day } = Civil::of(day);
    ((year & !0x7ff) ^ ((year << 11) + (month << 6) + day)).as_()
}

fn of_local(local: Local) -> i32 {
    of_date(local.day) ^ folded(local.nanos)
}

fn of_zone(zone: &Zone) -> i32 {
    match zone {
        Zone::Fixed(offset) => *offset,
        Zone::Named(name) => hash(&Value::text(&**name)),
    }
}

fn of_clock(nanos: i64, field: Field) -> Option<i64> {
    let hour = nanos / (3600 * SECOND);
    let from_one = |hour: i64, all: i64| if hour == 0 { all } else { hour };
    Some(match field {
        Field::NanoOfSecond => nanos % SECOND,
        Field::NanoOfDay => nanos,
        Field::MicroOfSecond => nanos % SECOND / 1000,
        Field::MicroOfDay => nanos / 1000,
        Field::MilliOfSecond => nanos % SECOND / 1_000_000,
        Field::MilliOfDay => nanos / 1_000_000,
        Field::SecondOfMinute => nanos / SECOND % 60,
        Field::SecondOfDay => nanos / SECOND,
        Field::MinuteOfHour => nanos / (60 * SECOND) % 60,
        Field::MinuteOfDay => nanos / (60 * SECOND),
        Field::HourOfAmPm => hour % 12,
        Field::ClockHourOfAmPm => from_one(hour % 12, 12),
        Field::HourOfDay => hour,
        Field::ClockHourOfDay => from_one(hour, 24),
        Field::AmPmOfDay => nanos / (DAY / 2),
        _ => return None,
    })
}

fn of_day(day: i64, field: Field) -> Option<i64> {
    let civil = Civil::of(day);
    Some(match field {
        Field::DayOfWeek => weekday(day),
        Field::AlignedDayOfWeekInMonth => (civil.day - 1) % 7 + 1,
        Field::AlignedDayOfWeekInYear => (civil.day_of_year() - 1) % 7 + 1,
        Field::DayOfMonth => civil.day,
        Field::DayOfYear => civil.day_of_year(),
        Field::EpochDay => day,
        Field::AlignedWeekOfMonth => (civil.day - 1) / 7 + 1,
        Field::AlignedWeekOfYear => (civil.day_of_year() - 1) / 7 + 1,
        Field::MonthOfYear => civil.month,
        Field::ProlepticMonth => civil.months(),
        Field::YearOfEra if civil.year >= 1 => civil.year,
        Field::YearOfEra => 1 - civil.year,
        Field::Year => civil.year,
        Field::Era => i64::from(civil.year >= 1),
        Field::DayOfQuarter => {
            let first = (civil.month - 1) / 3 * 3 + 1;
            civil.day_of_year() - first_day(first, is_leap(civil.year)) + 1
        }
        Field::QuarterOfYear => (civil.month - 1) / 3 + 1,
        Field::WeekOfWeekBasedYear => week(day).1,
        Field::WeekBasedYear => week(day).0,
        _ => return None,
    })
}
