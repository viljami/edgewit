//! How far two dates or times are apart.

use super::{
    DAY, Local, Seconds, Time, Unit,
    civil::Civil,
    long, unsupported,
    zoned::{in_zone, moved},
};
use crate::{
    fault::{Fault, null},
    run::Run,
};

/// `from.until(to, unit)`: whole units, below zero if `to` is earlier.
pub(crate) fn until(run: &mut Run<'_>, from: &Time, to: &Time, unit: Unit) -> Result<i64, Fault> {
    let refused = || unsupported("unit", unit.shown());
    let to = like(run, from, to)?;
    match (from, &to) {
        (Time::Date(from), Time::Date(to)) => days(*from, *to, unit),
        (Time::Clock(from), Time::Clock(to)) => {
            let one = unit.nanos().filter(|_| unit.is_of_time());
            Ok((to - from) / one.ok_or_else(refused)?)
        }
        (Time::Local(from), Time::Local(to)) | (Time::Offset(from, _), Time::Offset(to, _)) => {
            locals(*from, *to, unit)
        }
        (Time::Zoned(local, ..), Time::Zoned(other, ..)) if !unit.is_of_time() => {
            locals(*local, *other, unit)
        }
        _ => {
            let (Some(from), Some(to)) = (from.instant(), to.instant()) else {
                return Err(null());
            };
            let one = unit.nanos().ok_or_else(refused)?;
            long((to.whole() - from.whole()) / i128::from(one))
        }
    }
}

/// `to` as a value of the class of `from`.
fn like(run: &mut Run<'_>, from: &Time, to: &Time) -> Result<Time, Fault> {
    Ok(match from {
        Time::Date(_) => Time::Date(to.day().ok_or_else(|| to.lacks("LocalDate"))?),
        Time::Clock(_) => Time::Clock(to.clock().ok_or_else(|| to.lacks("LocalTime"))?),
        Time::Local(_) => Time::Local(to.local().ok_or_else(|| to.lacks("LocalDateTime"))?),
        Time::Instant(_) => Time::Instant(instant(to, "Instant")?),
        Time::Offset(_, offset) => {
            let at = instant(to, "OffsetDateTime")?;
            Time::Offset(Local::of(moved(at.seconds, *offset)?, at.nanos), *offset)
        }
        Time::Zoned(.., zone) => {
            let at = instant(to, "ZonedDateTime")?;
            in_zone(run, at, zone.clone())?
        }
        _ => return Err(null()),
    })
}

pub(crate) fn instant(of: &Time, what: &str) -> Result<Seconds, Fault> {
    let at = match of {
        Time::Old(_) => None,
        of => of.instant(),
    };
    at.ok_or_else(|| of.lacks(what))
}

fn locals(from: Local, to: Local, unit: Unit) -> Result<i64, Fault> {
    if unit.is_of_time() {
        let whole = |of: Local| i128::from(of.day) * i128::from(DAY) + i128::from(of.nanos);
        let one = unit.nanos().unwrap_or(1);
        return long((whole(to) - whole(from)) / i128::from(one));
    }
    // A day that is not over does not count.
    let day = if to.day > from.day && to.nanos < from.nanos {
        to.day - 1
    } else if to.day < from.day && to.nanos > from.nanos {
        to.day + 1
    } else {
        to.day
    };
    days(from.day, day, unit)
}

fn days(from: i64, to: i64, unit: Unit) -> Result<i64, Fault> {
    Ok(match unit {
        Unit::Days => to - from,
        Unit::Weeks => (to - from) / 7,
        Unit::Eras => {
            let era = |day| i64::from(Civil::of(day).year >= 1);
            era(to) - era(from)
        }
        _ => {
            let each = unit.months();
            months(from, to) / each.ok_or_else(|| unsupported("unit", unit.shown()))?
        }
    })
}

/// The whole months from one day to another.
fn months(from: i64, to: i64) -> i64 {
    // No month has 32 days.
    let place = |day: i64| {
        let civil = Civil::of(day);
        civil.months() * 32 + civil.day
    };
    (place(to) - place(from)) / 32
}

/// `Period.between`
pub(crate) fn period(from: i64, to: i64) -> Result<[i32; 3], Fault> {
    let (start, end) = (Civil::of(from), Civil::of(to));
    let mut months = end.months() - start.months();
    let mut days = end.day - start.day;
    if months > 0 && days < 0 {
        months -= 1;
        days = to - super::change::day_plus(from, months, Unit::Months)?;
    } else if months < 0 && days > 0 {
        months += 1;
        days -= super::civil::days_of(end.month, super::civil::is_leap(end.year));
    }
    let int = super::change::to_int;
    Ok([int(months / 12)?, int(months % 12)?, int(days)?])
}
