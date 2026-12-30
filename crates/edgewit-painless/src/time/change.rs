//! Later and earlier dates and times, and those with another value in a field.

use std::ops::RangeInclusive;

use super::{
    DAY, Field, Local, SECOND, Seconds, Time, Unit, civil,
    civil::Civil,
    invalid, long, overflow, unsupported,
    zoned::{in_zone, of_local},
};
use crate::{
    fault::{Fault, null},
    run::Run,
};

/// `of` with `count` more of `unit`.
pub(crate) fn plus(run: &mut Run<'_>, of: &Time, count: i64, unit: Unit) -> Result<Time, Fault> {
    let refused = || unsupported("unit", unit.shown());
    Ok(match of {
        Time::Date(day) => Time::Date(day_plus(*day, count, unit)?),
        Time::Clock(nanos) => {
            let one = unit.nanos().filter(|_| unit.is_of_time());
            let more = i128::from(count) * i128::from(one.ok_or_else(refused)?);
            let nanos = (i128::from(*nanos) + more).rem_euclid(DAY.into());
            Time::Clock(long(nanos)?)
        }
        Time::Local(local) => Time::Local(local_plus(*local, count, unit)?),
        Time::Offset(local, offset) => Time::Offset(local_plus(*local, count, unit)?, *offset),
        Time::Zoned(local, offset, zone) => {
            if unit.is_of_days() {
                let local = local_plus(*local, count, unit)?;
                return of_local(run, local, zone.clone(), Some(*offset));
            }
            let at = local_plus(*local, count, unit)?.instant(*offset);
            in_zone(run, at, zone.clone())?
        }
        Time::Instant(at) => {
            let one = unit.nanos().ok_or_else(refused)?;
            let at = Seconds::of(at.whole() + i128::from(count) * i128::from(one))?;
            Time::Instant(checked(at)?)
        }
        _ => return Err(refused()),
    })
}

/// The seconds that an `Instant` can be at: it goes one year further than dates.
pub(crate) const INSTANTS: RangeInclusive<i64> = -31_557_014_167_219_200..=31_556_889_864_403_199;

/// `at`, unless no `Instant` can be so far away.
pub(crate) fn checked(at: Seconds) -> Result<Seconds, Fault> {
    if !INSTANTS.contains(&at.seconds) {
        return Err(invalid("Instant exceeds minimum or maximum instant"));
    }
    Ok(at)
}

pub(crate) fn day_plus(day: i64, count: i64, unit: Unit) -> Result<i64, Fault> {
    let days = |each: i64| {
        let days = count
            .checked_mul(each)
            .and_then(|days| day.checked_add(days));
        let days = days.ok_or_else(overflow)?;
        // Java looks at the year first where the next month is the farthest that it has to go.
        let civil = Civil::of(day);
        let is_near = (1..60).contains(&(civil.day + days - day));
        if is_near && civil.month == 12 && days > Field::EpochDay.range().1 {
            Field::Year.check(civil.year + 1)?;
        }
        Field::EpochDay.check(days)
    };
    match unit {
        Unit::Days => days(1),
        Unit::Weeks => days(7),
        Unit::Eras => {
            let era = i64::from(Civil::of(day).year >= 1);
            day_with(
                day,
                Field::Era,
                era.checked_add(count).ok_or_else(overflow)?,
            )
        }
        _ => {
            let each = unit
                .months()
                .ok_or_else(|| unsupported("unit", unit.shown()))?;
            let civil = Civil::of(day);
            let months = count
                .checked_mul(each)
                .and_then(|months| months.checked_add(civil.months()))
                .ok_or_else(overflow)?;
            let (year, month) = (months.div_euclid(12), months.rem_euclid(12) + 1);
            Civil::fitted(year, month, civil.day).map(Civil::days)
        }
    }
}

fn local_plus(local: Local, count: i64, unit: Unit) -> Result<Local, Fault> {
    if unit.is_of_time() {
        let one = unit.nanos().unwrap_or_default();
        return later(local, i128::from(count) * i128::from(one));
    }
    Ok(Local {
        day: day_plus(local.day, count, unit)?,
        ..local
    })
}

/// `local` and `nanos` after it.
pub(crate) fn later(local: Local, nanos: i128) -> Result<Local, Fault> {
    let day = i128::from(DAY);
    let whole = i128::from(local.day) * day + i128::from(local.nanos) + nanos;
    Ok(Local {
        day: Field::EpochDay.check(long(whole.div_euclid(day))?)?,
        nanos: long(whole.rem_euclid(day))?,
    })
}

/// `of` with `amount`, a `Duration` or a `Period`, added to it `times` times: once, or taken away for -1.
pub(crate) fn plus_amount(
    run: &mut Run<'_>,
    of: &Time,
    amount: &Time,
    times: i64,
) -> Result<Time, Fault> {
    let mut sum = of.clone();
    let parts = match amount {
        Time::Duration(length) => {
            vec![(length.seconds, Unit::Seconds), (length.nanos, Unit::Nanos)]
        }
        Time::Period([years, months, days]) => {
            let years = i64::from(*years);
            let months = i64::from(*months);
            let first = if months == 0 {
                (years, Unit::Years)
            } else {
                (years * 12 + months, Unit::Months)
            };
            vec![first, (i64::from(*days), Unit::Days)]
        }
        _ => return Err(null()),
    };
    for (count, unit) in parts {
        if count != 0 {
            let count = count.checked_mul(times).ok_or_else(overflow)?;
            sum = plus(run, &sum, count, unit)?;
        }
    }
    Ok(sum)
}

/// `with(field, value)`
pub(crate) fn with(run: &mut Run<'_>, of: &Time, field: Field, value: i64) -> Result<Time, Fault> {
    let refused = || unsupported("field", field.shown());
    Ok(match of {
        Time::Date(day) => Time::Date(day_with(*day, field, value)?),
        Time::Clock(nanos) => Time::Clock(clock_with(*nanos, field, value)?),
        Time::Local(local) => Time::Local(local_with(*local, field, value)?),
        Time::Offset(local, offset) => match field {
            Field::InstantSeconds => {
                let at = super::zoned::moved(value, *offset)?;
                Time::Offset(Local::of(at, local.nanos % SECOND), *offset)
            }
            Field::OffsetSeconds => Time::Offset(*local, to_int(field.check(value)?)?),
            _ => Time::Offset(local_with(*local, field, value)?, *offset),
        },
        Time::Zoned(local, offset, zone) => match field {
            Field::InstantSeconds => {
                let nanos = local.nanos % SECOND;
                let at = Seconds {
                    seconds: value,
                    nanos,
                };
                in_zone(run, at, zone.clone())?
            }
            Field::OffsetSeconds => {
                let offset = to_int(field.check(value)?)?;
                of_local(run, *local, zone.clone(), Some(offset))?
            }
            _ => {
                let local = local_with(*local, field, value)?;
                of_local(run, local, zone.clone(), Some(*offset))?
            }
        },
        Time::Instant(at) => {
            field.check(value)?;
            Time::Instant(match field {
                Field::InstantSeconds => checked(Seconds {
                    seconds: value,
                    ..*at
                })?,
                Field::NanoOfSecond => Seconds {
                    nanos: value,
                    ..*at
                },
                Field::MicroOfSecond => Seconds {
                    nanos: value * 1000,
                    ..*at
                },
                Field::MilliOfSecond => Seconds {
                    nanos: value * 1_000_000,
                    ..*at
                },
                _ => return Err(refused()),
            })
        }
        _ => return Err(refused()),
    })
}

/// `of` as an `int`.
pub(crate) fn to_int(of: i64) -> Result<i32, Fault> {
    i32::try_from(of).map_err(|_| crate::fault::thrown("ArithmeticException", "integer overflow"))
}

fn local_with(local: Local, field: Field, value: i64) -> Result<Local, Fault> {
    Ok(if field.is_of_time() {
        Local {
            nanos: clock_with(local.nanos, field, value)?,
            ..local
        }
    } else {
        Local {
            day: day_with(local.day, field, value)?,
            ..local
        }
    })
}

pub(crate) fn clock_with(nanos: i64, field: Field, value: i64) -> Result<i64, Fault> {
    if !field.is_of_time() {
        return Err(unsupported("field", field.shown()));
    }
    field.check(value)?;
    let (minute, hour) = (60 * SECOND, 3600 * SECOND);
    // Replaces what there is of `all` in steps of `one`.
    let put = |all: i64, one: i64, value: i64| nanos - nanos % all + value * one + nanos % one;
    Ok(match field {
        Field::NanoOfSecond => put(SECOND, 1, value),
        Field::NanoOfDay => value,
        Field::MicroOfSecond => put(SECOND, 1000, value) - nanos % 1000,
        Field::MicroOfDay => value * 1000,
        Field::MilliOfSecond => put(SECOND, 1_000_000, value) - nanos % 1_000_000,
        Field::MilliOfDay => value * 1_000_000,
        Field::SecondOfMinute => put(minute, SECOND, value),
        Field::SecondOfDay => put(DAY, SECOND, value),
        Field::MinuteOfHour => put(hour, minute, value),
        Field::MinuteOfDay => put(DAY, minute, value),
        Field::HourOfAmPm | Field::ClockHourOfAmPm => put(DAY / 2, hour, value % 12),
        Field::HourOfDay | Field::ClockHourOfDay => put(DAY, hour, value % 24),
        _ => put(DAY, DAY / 2, value),
    })
}

pub(crate) fn day_with(day: i64, field: Field, value: i64) -> Result<i64, Fault> {
    if !field.is_of_days() {
        return Err(unsupported("field", field.shown()));
    }
    field.check(value)?;
    let now = Time::Date(day).has(field).unwrap_or_default();
    let civil = Civil::of(day);
    let fitted = |year: i64, month: i64| Civil::fitted(year, month, civil.day).map(Civil::days);
    match field {
        Field::DayOfWeek
        | Field::AlignedDayOfWeekInMonth
        | Field::AlignedDayOfWeekInYear
        | Field::DayOfQuarter => day_plus(day, value - now, Unit::Days),
        Field::AlignedWeekOfMonth | Field::AlignedWeekOfYear | Field::WeekOfWeekBasedYear => {
            day_plus(day, value - now, Unit::Weeks)
        }
        Field::DayOfMonth => Civil::checked(civil.year, civil.month, value).map(Civil::days),
        Field::DayOfYear => civil::of_year(civil.year, value),
        Field::EpochDay => Ok(value),
        Field::MonthOfYear => fitted(civil.year, value),
        Field::QuarterOfYear => day_plus(day, (value - now) * 3, Unit::Months),
        Field::ProlepticMonth => day_plus(day, value - now, Unit::Months),
        Field::YearOfEra if civil.year < 1 => fitted(1 - value, civil.month),
        Field::Era if now == value => Ok(day),
        Field::Era => fitted(1 - civil.year, civil.month),
        Field::WeekBasedYear => {
            // The same weekday of the same week, or of the last one.
            let (_, week) = civil::week(day);
            let first = first_week(value);
            let last = (first_week(value + 1) - first) / 7;
            let weekday = civil::weekday(day) - 1;
            Field::EpochDay.check(first + (week.min(last) - 1) * 7 + weekday)
        }
        _ => fitted(value, civil.month),
    }
}

/// The Monday of the first week of `year`.
fn first_week(year: i64) -> i64 {
    let fourth = Civil {
        year,
        month: 1,
        day: 4,
    };
    let day = fourth.days();
    day - civil::weekday(day) + 1
}

/// `truncatedTo(unit)`
pub(crate) fn truncated(run: &mut Run<'_>, of: &Time, unit: Unit) -> Result<Time, Fault> {
    let one = unit.nanos().ok_or_else(|| {
        let why = "Unit is too large to be used for truncation";
        crate::fault::thrown("UnsupportedTemporalTypeException", why)
    })?;
    let cut = |nanos: i64| nanos - nanos % one;
    let cut_local = |local: &Local| Local {
        nanos: cut(local.nanos),
        ..*local
    };
    Ok(match of {
        Time::Clock(nanos) => Time::Clock(cut(*nanos)),
        Time::Local(local) => Time::Local(cut_local(local)),
        Time::Offset(local, offset) => Time::Offset(cut_local(local), *offset),
        Time::Zoned(local, offset, zone) => {
            return of_local(run, cut_local(local), zone.clone(), Some(*offset));
        }
        Time::Instant(at) => {
            let local = cut_local(&Local::of(at.seconds, at.nanos));
            Time::Instant(local.instant(0))
        }
        _ => return Err(null()),
    })
}
