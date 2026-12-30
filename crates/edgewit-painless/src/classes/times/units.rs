//! `ChronoUnit`, `ChronoField`, `IsoFields` and `TemporalAdjusters`.

use super::{Time, field, kept, names::constant, parents::number, time, unit};
use crate::{
    classes::{Done, Listed, given::long},
    fault::{Fault, null},
    run::Run,
    time::{Adjuster, Field, Unit, change, until::until},
    types::Type,
    value::Value,
};

/// Puts the value of a field into a date or a time.
fn put(run: &mut Run<'_>, of: &[Value]) -> Done {
    change::with(run, time(of, 1)?, field(of, 0)?, long(of, 2)?).map(kept)
}

const FIELD: Listed = Listed {
    name: "java.time.temporal.TemporalField",
    has: &[
        ("Temporal adjustInto(Temporal,long)", put),
        ("long getFrom(TemporalAccessor)", |_, of| {
            time(of, 1)?.part(field(of, 0)?).map(Value::Long)
        }),
        ("boolean isDateBased()", |_, of| {
            Ok(Value::Bool(field(of, 0)?.is_of_days()))
        }),
        ("boolean isSupportedBy(TemporalAccessor)", |_, of| {
            Ok(Value::Bool(time(of, 1)?.has(field(of, 0)?).is_some()))
        }),
        ("boolean isTimeBased()", |_, of| {
            Ok(Value::Bool(field(of, 0)?.is_of_time()))
        }),
    ],
    ..Listed::PLAIN
};

const CHRONO_FIELD: Listed = Listed {
    name: "java.time.temporal.ChronoField",
    is: &["Enum", "TemporalField"],
    has: &[
        ("int checkValidIntValue(long)", |_, of| {
            let value = field(of, 0)?.check(number(of, 1)?)?;
            change::to_int(value).map(Value::Int)
        }),
        ("long checkValidValue(long)", |_, of| {
            field(of, 0)?.check(number(of, 1)?).map(Value::Long)
        }),
        ("TemporalUnit getBaseUnit()", |_, of| {
            Ok(kept(Time::Unit(field(of, 0)?.units().0)))
        }),
        ("TemporalUnit getRangeUnit()", |_, of| {
            Ok(kept(Time::Unit(field(of, 0)?.units().1)))
        }),
        ("static ChronoField valueOf(String)", |_, of| {
            constant(of, "java.time.temporal.ChronoField", fields())
        }),
        ("static ChronoField[] values()", |_, _| {
            Ok(Value::array(
                Type::class("ChronoField"),
                fields().map(kept).collect(),
            ))
        }),
    ],
    constants: &[
        ("ChronoField ALIGNED_DAY_OF_WEEK_IN_MONTH", || {
            kept(Time::Field(Field::AlignedDayOfWeekInMonth))
        }),
        ("ChronoField ALIGNED_DAY_OF_WEEK_IN_YEAR", || {
            kept(Time::Field(Field::AlignedDayOfWeekInYear))
        }),
        ("ChronoField ALIGNED_WEEK_OF_MONTH", || {
            kept(Time::Field(Field::AlignedWeekOfMonth))
        }),
        ("ChronoField ALIGNED_WEEK_OF_YEAR", || {
            kept(Time::Field(Field::AlignedWeekOfYear))
        }),
        ("ChronoField AMPM_OF_DAY", || {
            kept(Time::Field(Field::AmPmOfDay))
        }),
        ("ChronoField CLOCK_HOUR_OF_AMPM", || {
            kept(Time::Field(Field::ClockHourOfAmPm))
        }),
        ("ChronoField CLOCK_HOUR_OF_DAY", || {
            kept(Time::Field(Field::ClockHourOfDay))
        }),
        ("ChronoField DAY_OF_MONTH", || {
            kept(Time::Field(Field::DayOfMonth))
        }),
        ("ChronoField DAY_OF_WEEK", || {
            kept(Time::Field(Field::DayOfWeek))
        }),
        ("ChronoField DAY_OF_YEAR", || {
            kept(Time::Field(Field::DayOfYear))
        }),
        ("ChronoField EPOCH_DAY", || {
            kept(Time::Field(Field::EpochDay))
        }),
        ("ChronoField ERA", || kept(Time::Field(Field::Era))),
        ("ChronoField HOUR_OF_AMPM", || {
            kept(Time::Field(Field::HourOfAmPm))
        }),
        ("ChronoField HOUR_OF_DAY", || {
            kept(Time::Field(Field::HourOfDay))
        }),
        ("ChronoField INSTANT_SECONDS", || {
            kept(Time::Field(Field::InstantSeconds))
        }),
        ("ChronoField MICRO_OF_DAY", || {
            kept(Time::Field(Field::MicroOfDay))
        }),
        ("ChronoField MICRO_OF_SECOND", || {
            kept(Time::Field(Field::MicroOfSecond))
        }),
        ("ChronoField MILLI_OF_DAY", || {
            kept(Time::Field(Field::MilliOfDay))
        }),
        ("ChronoField MILLI_OF_SECOND", || {
            kept(Time::Field(Field::MilliOfSecond))
        }),
        ("ChronoField MINUTE_OF_DAY", || {
            kept(Time::Field(Field::MinuteOfDay))
        }),
        ("ChronoField MINUTE_OF_HOUR", || {
            kept(Time::Field(Field::MinuteOfHour))
        }),
        ("ChronoField MONTH_OF_YEAR", || {
            kept(Time::Field(Field::MonthOfYear))
        }),
        ("ChronoField NANO_OF_DAY", || {
            kept(Time::Field(Field::NanoOfDay))
        }),
        ("ChronoField NANO_OF_SECOND", || {
            kept(Time::Field(Field::NanoOfSecond))
        }),
        ("ChronoField OFFSET_SECONDS", || {
            kept(Time::Field(Field::OffsetSeconds))
        }),
        ("ChronoField PROLEPTIC_MONTH", || {
            kept(Time::Field(Field::ProlepticMonth))
        }),
        ("ChronoField SECOND_OF_DAY", || {
            kept(Time::Field(Field::SecondOfDay))
        }),
        ("ChronoField SECOND_OF_MINUTE", || {
            kept(Time::Field(Field::SecondOfMinute))
        }),
        ("ChronoField YEAR", || kept(Time::Field(Field::Year))),
        ("ChronoField YEAR_OF_ERA", || {
            kept(Time::Field(Field::YearOfEra))
        }),
    ],
    ..Listed::PLAIN
};

/// The fields of `ChronoField`.
fn fields() -> impl Iterator<Item = Time> {
    Field::ALL
        .into_iter()
        .take(30)
        .map(|(field, ..)| Time::Field(field))
}

const ISO_FIELDS: Listed = Listed {
    name: "java.time.temporal.IsoFields",
    constants: &[
        ("TemporalField DAY_OF_QUARTER", || {
            kept(Time::Field(Field::DayOfQuarter))
        }),
        ("TemporalField QUARTER_OF_YEAR", || {
            kept(Time::Field(Field::QuarterOfYear))
        }),
        ("TemporalField WEEK_OF_WEEK_BASED_YEAR", || {
            kept(Time::Field(Field::WeekOfWeekBasedYear))
        }),
        ("TemporalField WEEK_BASED_YEAR", || {
            kept(Time::Field(Field::WeekBasedYear))
        }),
    ],
    ..Listed::PLAIN
};

const UNIT: Listed = Listed {
    name: "java.time.temporal.TemporalUnit",
    has: &[
        ("Temporal addTo(Temporal,long)", |run, of| {
            change::plus(run, time(of, 1)?, long(of, 2)?, unit(of, 0)?).map(kept)
        }),
        ("long between(Temporal,Temporal)", |run, of| {
            until(run, time(of, 1)?, time(of, 2)?, unit(of, 0)?).map(Value::Long)
        }),
        ("Duration getDuration()", |_, of| {
            Ok(kept(Time::Duration(unit(of, 0)?.duration())))
        }),
        ("boolean isDateBased()", |_, of| {
            Ok(Value::Bool(unit(of, 0)?.is_of_days()))
        }),
        ("boolean isDurationEstimated()", |_, of| {
            Ok(Value::Bool(!unit(of, 0)?.is_of_time()))
        }),
        ("boolean isTimeBased()", |_, of| {
            Ok(Value::Bool(unit(of, 0)?.is_of_time()))
        }),
    ],
    ..Listed::PLAIN
};

fn units() -> impl Iterator<Item = Time> {
    Unit::ALL.into_iter().map(|(unit, ..)| Time::Unit(unit))
}

const CHRONO_UNIT: Listed = Listed {
    name: "java.time.temporal.ChronoUnit",
    is: &["Enum", "TemporalUnit"],
    has: &[
        ("static ChronoUnit valueOf(String)", |_, of| {
            constant(of, "java.time.temporal.ChronoUnit", units())
        }),
        ("static ChronoUnit[] values()", |_, _| {
            Ok(Value::array(
                Type::class("ChronoUnit"),
                units().map(kept).collect(),
            ))
        }),
    ],
    constants: &[
        ("ChronoUnit CENTURIES", || kept(Time::Unit(Unit::Centuries))),
        ("ChronoUnit DAYS", || kept(Time::Unit(Unit::Days))),
        ("ChronoUnit DECADES", || kept(Time::Unit(Unit::Decades))),
        ("ChronoUnit ERAS", || kept(Time::Unit(Unit::Eras))),
        ("ChronoUnit FOREVER", || kept(Time::Unit(Unit::Forever))),
        ("ChronoUnit HALF_DAYS", || kept(Time::Unit(Unit::HalfDays))),
        ("ChronoUnit HOURS", || kept(Time::Unit(Unit::Hours))),
        ("ChronoUnit MICROS", || kept(Time::Unit(Unit::Micros))),
        ("ChronoUnit MILLENNIA", || kept(Time::Unit(Unit::Millennia))),
        ("ChronoUnit MILLIS", || kept(Time::Unit(Unit::Millis))),
        ("ChronoUnit MINUTES", || kept(Time::Unit(Unit::Minutes))),
        ("ChronoUnit MONTHS", || kept(Time::Unit(Unit::Months))),
        ("ChronoUnit NANOS", || kept(Time::Unit(Unit::Nanos))),
        ("ChronoUnit SECONDS", || kept(Time::Unit(Unit::Seconds))),
        ("ChronoUnit WEEKS", || kept(Time::Unit(Unit::Weeks))),
        ("ChronoUnit YEARS", || kept(Time::Unit(Unit::Years))),
    ],
    ..Listed::PLAIN
};

fn weekday(of: &[Value], at: usize) -> Result<i64, Fault> {
    match time(of, at)? {
        Time::Weekday(day) => Ok(*day),
        _ => Err(null()),
    }
}

fn adjuster(of: Adjuster) -> Value {
    kept(Time::Adjuster(of))
}

const ADJUSTERS: Listed = Listed {
    name: "java.time.temporal.TemporalAdjusters",
    has: &[
        (
            "static TemporalAdjuster dayOfWeekInMonth(int,DayOfWeek)",
            |_, of| Ok(adjuster(Adjuster::InMonth(number(of, 0)?, weekday(of, 1)?))),
        ),
        ("static TemporalAdjuster firstDayOfMonth()", |_, _| {
            Ok(adjuster(Adjuster::FirstOfMonth))
        }),
        ("static TemporalAdjuster firstDayOfNextMonth()", |_, _| {
            Ok(adjuster(Adjuster::FirstOfNextMonth))
        }),
        ("static TemporalAdjuster firstDayOfNextYear()", |_, _| {
            Ok(adjuster(Adjuster::FirstOfNextYear))
        }),
        ("static TemporalAdjuster firstDayOfYear()", |_, _| {
            Ok(adjuster(Adjuster::FirstOfYear))
        }),
        (
            "static TemporalAdjuster firstInMonth(DayOfWeek)",
            |_, of| Ok(adjuster(Adjuster::InMonth(1, weekday(of, 0)?))),
        ),
        ("static TemporalAdjuster lastDayOfMonth()", |_, _| {
            Ok(adjuster(Adjuster::LastOfMonth))
        }),
        ("static TemporalAdjuster lastDayOfYear()", |_, _| {
            Ok(adjuster(Adjuster::LastOfYear))
        }),
        ("static TemporalAdjuster lastInMonth(DayOfWeek)", |_, of| {
            Ok(adjuster(Adjuster::InMonth(-1, weekday(of, 0)?)))
        }),
        ("static TemporalAdjuster next(DayOfWeek)", |_, of| {
            Ok(adjuster(Adjuster::Next(weekday(of, 0)?)))
        }),
        ("static TemporalAdjuster nextOrSame(DayOfWeek)", |_, of| {
            Ok(adjuster(Adjuster::NextOrSame(weekday(of, 0)?)))
        }),
        ("static TemporalAdjuster previous(DayOfWeek)", |_, of| {
            Ok(adjuster(Adjuster::Previous(weekday(of, 0)?)))
        }),
        (
            "static TemporalAdjuster previousOrSame(DayOfWeek)",
            |_, of| Ok(adjuster(Adjuster::PreviousOrSame(weekday(of, 0)?))),
        ),
    ],
    ..Listed::PLAIN
};

pub(in crate::classes) const CLASSES: &[Listed] = &[
    FIELD,
    CHRONO_FIELD,
    ISO_FIELDS,
    UNIT,
    CHRONO_UNIT,
    ADJUSTERS,
];
