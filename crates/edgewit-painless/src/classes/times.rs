//! `java.time`, and `Date` and `Locale` of `java.util`.

use super::{Done, Listed, Native, given::object};
use crate::{
    fault::{Fault, null},
    run::Run,
    time::{Field, Time, Unit, change, unsupported, until::until},
    value::{Object, Value},
};

mod amounts;
mod clocks;
mod dates;
mod formats;
mod instants;
mod names;
mod parents;
mod units;
mod zones;

pub(super) const FILES: [&[Listed]; 9] = [
    parents::CLASSES,
    dates::CLASSES,
    clocks::CLASSES,
    instants::CLASSES,
    zones::CLASSES,
    amounts::CLASSES,
    names::CLASSES,
    units::CLASSES,
    formats::CLASSES,
];

type Members = &'static [(&'static str, Native)];

fn kept(of: Time) -> Value {
    Value::object(Object::Time(of))
}

fn time(of: &[Value], at: usize) -> Result<&Time, Fault> {
    match object(of, at)? {
        Object::Time(time) => Ok(time),
        _ => Err(null()),
    }
}

fn unit(of: &[Value], at: usize) -> Result<Unit, Fault> {
    match time(of, at)? {
        Time::Unit(unit) => Ok(*unit),
        _ => Err(null()),
    }
}

fn field(of: &[Value], at: usize) -> Result<Field, Fault> {
    match time(of, at)? {
        Time::Field(field) => Ok(*field),
        _ => Err(null()),
    }
}

/// The value of `field`, as an `int`.
fn part(of: &[Value], field: Field) -> Done {
    change::to_int(time(of, 0)?.part(field)?).map(Value::Int)
}

/// `plusDays(count)`, or `minusDays(count)` for a `sign` of -1.
fn moved(run: &mut Run<'_>, of: &[Value], unit: Unit, sign: i64) -> Done {
    let count = super::given::long(of, 1)?;
    more(run, time(of, 0)?, (count, unit), sign)
}

fn more(run: &mut Run<'_>, of: &Time, (count, unit): (i64, Unit), sign: i64) -> Done {
    let count = i128::from(count) * i128::from(sign);
    // The one number whose opposite is too large.
    let last = i64::try_from(count).is_err();
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    let sum = change::plus(run, of, count, unit)?;
    Ok(kept(if last {
        change::plus(run, &sum, 1, unit)?
    } else {
        sum
    }))
}

/// `withYear(value)` and the like.
fn with(run: &mut Run<'_>, of: &[Value], field: Field) -> Done {
    let value = super::given::long(of, 1)?;
    change::with(run, time(of, 0)?, field, value).map(kept)
}

fn adjusted(run: &mut Run<'_>, of: &[Value]) -> Done {
    adjust(run, time(of, 0)?, time(of, 1)?).map(kept)
}

/// `of.with(adjuster)`: a date and a time are adjusters too.
fn adjust(run: &mut Run<'_>, of: &Time, adjuster: &Time) -> Result<Time, Fault> {
    let set = |run: &mut Run<'_>, of: &Time, field: Field, value: Option<i64>| {
        let value = value.ok_or_else(|| adjuster.lacks("a value"))?;
        change::with(run, of, field, value)
    };
    match adjuster {
        Time::Adjuster(adjuster) => {
            let field = adjuster.field();
            let day = of
                .day()
                .ok_or_else(|| unsupported("field", field.shown()))?;
            change::with(run, of, Field::EpochDay, adjuster.of(day)?)
        }
        Time::Date(day) => set(run, of, Field::EpochDay, Some(*day)),
        Time::Clock(nanos) => set(run, of, Field::NanoOfDay, Some(*nanos)),
        Time::Local(local) => {
            let dated = set(run, of, Field::EpochDay, Some(local.day))?;
            set(run, &dated, Field::NanoOfDay, Some(local.nanos))
        }
        Time::Weekday(day) => set(run, of, Field::DayOfWeek, Some(*day)),
        Time::Month(month) => set(run, of, Field::MonthOfYear, Some(*month)),
        Time::Instant(at) => {
            let sought = set(run, of, Field::InstantSeconds, Some(at.seconds))?;
            set(run, &sought, Field::NanoOfSecond, Some(at.nanos))
        }
        Time::Zone(_) => set(
            run,
            of,
            Field::OffsetSeconds,
            adjuster.offset().map(i64::from),
        ),
        _ => Err(null()),
    }
}

fn added(run: &mut Run<'_>, of: &[Value], sign: i64) -> Done {
    change::plus_amount(run, time(of, 0)?, time(of, 1)?, sign).map(kept)
}

/// What every date and time has that can be moved.
const MOVED: Members = &[
    ("this plus(TemporalAmount)", |run, of| added(run, of, 1)),
    ("this minus(TemporalAmount)", |run, of| added(run, of, -1)),
    ("this plus(long,TemporalUnit)", |run, of| {
        moved(run, of, unit(of, 2)?, 1)
    }),
    ("this minus(long,TemporalUnit)", |run, of| {
        moved(run, of, unit(of, 2)?, -1)
    }),
    ("this with(TemporalAdjuster)", adjusted),
    ("this with(TemporalField,long)", |run, of| {
        let value = super::given::long(of, 2)?;
        change::with(run, time(of, 0)?, field(of, 1)?, value).map(kept)
    }),
];

/// What has a date.
const DATED: Members = &[
    ("int getDayOfMonth()", |_, of| part(of, Field::DayOfMonth)),
    ("DayOfWeek getDayOfWeek()", weekday),
    ("int getDayOfYear()", |_, of| part(of, Field::DayOfYear)),
    ("Month getMonth()", |_, of| {
        time(of, 0)?
            .part(Field::MonthOfYear)
            .map(|month| kept(Time::Month(month)))
    }),
    ("int getMonthValue()", |_, of| part(of, Field::MonthOfYear)),
    ("int getYear()", |_, of| part(of, Field::Year)),
    ("this minusDays(long)", |run, of| {
        moved(run, of, Unit::Days, -1)
    }),
    ("this minusMonths(long)", |run, of| {
        moved(run, of, Unit::Months, -1)
    }),
    ("this minusWeeks(long)", |run, of| {
        moved(run, of, Unit::Weeks, -1)
    }),
    ("this minusYears(long)", |run, of| {
        moved(run, of, Unit::Years, -1)
    }),
    ("this plusDays(long)", |run, of| {
        moved(run, of, Unit::Days, 1)
    }),
    ("this plusMonths(long)", |run, of| {
        moved(run, of, Unit::Months, 1)
    }),
    ("this plusWeeks(long)", |run, of| {
        moved(run, of, Unit::Weeks, 1)
    }),
    ("this plusYears(long)", |run, of| {
        moved(run, of, Unit::Years, 1)
    }),
    ("this withDayOfMonth(int)", |run, of| {
        with(run, of, Field::DayOfMonth)
    }),
    ("this withDayOfYear(int)", |run, of| {
        with(run, of, Field::DayOfYear)
    }),
    ("this withMonth(int)", |run, of| {
        with(run, of, Field::MonthOfYear)
    }),
    ("this withYear(int)", |run, of| with(run, of, Field::Year)),
];

/// What has a time of day.
const CLOCKED: Members = &[
    ("int getHour()", |_, of| part(of, Field::HourOfDay)),
    ("int getMinute()", |_, of| part(of, Field::MinuteOfHour)),
    ("int getNano()", |_, of| part(of, Field::NanoOfSecond)),
    ("int getSecond()", |_, of| part(of, Field::SecondOfMinute)),
    ("this minusHours(long)", |run, of| {
        moved(run, of, Unit::Hours, -1)
    }),
    ("this minusMinutes(long)", |run, of| {
        moved(run, of, Unit::Minutes, -1)
    }),
    ("this minusNanos(long)", |run, of| {
        moved(run, of, Unit::Nanos, -1)
    }),
    ("this minusSeconds(long)", |run, of| {
        moved(run, of, Unit::Seconds, -1)
    }),
    ("this plusHours(long)", |run, of| {
        moved(run, of, Unit::Hours, 1)
    }),
    ("this plusMinutes(long)", |run, of| {
        moved(run, of, Unit::Minutes, 1)
    }),
    ("this plusNanos(long)", |run, of| {
        moved(run, of, Unit::Nanos, 1)
    }),
    ("this plusSeconds(long)", |run, of| {
        moved(run, of, Unit::Seconds, 1)
    }),
    ("this truncatedTo(TemporalUnit)", |run, of| {
        change::truncated(run, time(of, 0)?, unit(of, 1)?).map(kept)
    }),
    ("this withHour(int)", |run, of| {
        with(run, of, Field::HourOfDay)
    }),
    ("this withMinute(int)", |run, of| {
        with(run, of, Field::MinuteOfHour)
    }),
    ("this withSecond(int)", |run, of| {
        with(run, of, Field::SecondOfMinute)
    }),
];

fn weekday(_: &mut Run<'_>, of: &[Value]) -> Done {
    let day = time(of, 0)?.part(Field::DayOfWeek)?;
    Ok(kept(Time::Weekday(day)))
}

/// Whether the first is before the second (-1), after it (1) or neither (0) on the line of time.
fn order(of: &[Value]) -> Result<std::cmp::Ordering, Fault> {
    let (one, two) = (time(of, 0)?, time(of, 1)?);
    if let (Some(one), Some(two)) = (one.instant(), two.instant()) {
        return Ok(one.cmp(&two));
    }
    match (one, two) {
        (Time::Date(one), Time::Date(two)) | (Time::Clock(one), Time::Clock(two)) => {
            Ok(one.cmp(two))
        }
        (Time::Local(one), Time::Local(two)) => Ok(one.cmp(two)),
        _ => Err(null()),
    }
}

fn is_before(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::Bool(order(of)?.is_lt()))
}

fn is_after(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::Bool(order(of)?.is_gt()))
}

fn is_equal(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::Bool(order(of)?.is_eq()))
}

/// `compareTo`
fn compared(_: &mut Run<'_>, of: &[Value]) -> Done {
    crate::time::compare(time(of, 0)?, time(of, 1)?)
        .map(Value::Int)
        .ok_or_else(null)
}

/// How many of `unit` there are from the time at `from` to the next one.
fn between(run: &mut Run<'_>, of: &[Value], from: usize, unit: Unit) -> Done {
    until(run, time(of, from)?, time(of, from + 1)?, unit).map(Value::Long)
}
