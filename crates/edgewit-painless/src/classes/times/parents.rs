//! What dates and times have in common: the interfaces of `java.time.temporal` and `java.time.chrono`.

use super::{
    adjusted, between, compared, field, is_after, is_before, is_equal, kept, order, time, unit,
};
use crate::{
    classes::{Listed, given::long},
    fault::null,
    time::{Field, Time, change, civil, until::instant},
    value::Value,
};

pub(in crate::classes) const CLASSES: &[Listed] = &[
    Listed {
        name: "java.time.temporal.TemporalAccessor",
        has: &[
            ("int get(TemporalField)", |_, of| {
                let part = time(of, 0)?.small_part(field(of, 1)?)?;
                change::to_int(part).map(Value::Int)
            }),
            ("long getLong(TemporalField)", |_, of| {
                time(of, 0)?.part(field(of, 1)?).map(Value::Long)
            }),
            ("boolean isSupported(TemporalField)", |_, of| {
                Ok(Value::Bool(time(of, 0)?.has(field(of, 1)?).is_some()))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.temporal.Temporal",
        is: &["TemporalAccessor"],
        shares: &[super::MOVED],
        has: &[("long until(Temporal,TemporalUnit)", |run, of| {
            between(run, of, 0, unit(of, 2)?)
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.temporal.TemporalAdjuster",
        has: &[("Temporal adjustInto(Temporal)", |run, of| {
            adjusted(run, &[of[1].clone(), of[0].clone()])
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.chrono.ChronoLocalDate",
        is: &["Temporal", "TemporalAdjuster", "Comparable"],
        has: &[
            ("int compareTo(ChronoLocalDate)", compared),
            ("String format(DateTimeFormatter)", super::formats::written),
            ("boolean isAfter(ChronoLocalDate)", is_after),
            ("boolean isBefore(ChronoLocalDate)", is_before),
            ("boolean isEqual(ChronoLocalDate)", is_equal),
            ("boolean isLeapYear()", |_, of| {
                let year = time(of, 0)?.part(Field::Year)?;
                Ok(Value::Bool(civil::is_leap(year)))
            }),
            ("int lengthOfMonth()", |_, of| {
                let day = time(of, 0)?;
                let is_leap = civil::is_leap(day.part(Field::Year)?);
                let days = civil::days_of(day.part(Field::MonthOfYear)?, is_leap);
                change::to_int(days).map(Value::Int)
            }),
            ("int lengthOfYear()", |_, of| {
                let days = civil::days_in(time(of, 0)?.part(Field::Year)?);
                change::to_int(days).map(Value::Int)
            }),
            ("long toEpochDay()", |_, of| {
                time(of, 0)?.part(Field::EpochDay).map(Value::Long)
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.chrono.ChronoLocalDateTime",
        is: &["Temporal", "TemporalAdjuster", "Comparable"],
        has: &[
            ("int compareTo(ChronoLocalDateTime)", compared),
            ("String format(DateTimeFormatter)", super::formats::written),
            ("boolean isAfter(ChronoLocalDateTime)", is_after),
            ("boolean isBefore(ChronoLocalDateTime)", is_before),
            ("boolean isEqual(ChronoLocalDateTime)", is_equal),
            ("long toEpochSecond(ZoneOffset)", |_, of| {
                Ok(Value::Long(at_offset(of)?.seconds))
            }),
            ("Instant toInstant(ZoneOffset)", |_, of| {
                Ok(kept(Time::Instant(at_offset(of)?)))
            }),
            ("LocalTime toLocalTime()", clock),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.chrono.ChronoZonedDateTime",
        is: &["Temporal", "Comparable"],
        has: &[
            ("int compareTo(ChronoZonedDateTime)", compared),
            ("String format(DateTimeFormatter)", super::formats::written),
            ("ZoneOffset getOffset()", offset),
            ("ZoneId getZone()", |_, of| {
                let zone = time(of, 0)?.zone().ok_or_else(null)?;
                Ok(kept(Time::Zone(zone)))
            }),
            ("boolean isAfter(ChronoZonedDateTime)", is_after),
            ("boolean isBefore(ChronoZonedDateTime)", is_before),
            ("boolean isEqual(ChronoZonedDateTime)", |_, of| {
                Ok(Value::Bool(order(of)?.is_eq()))
            }),
            ("long toEpochSecond()", epoch_second),
            ("Instant toInstant()", to_instant),
            ("LocalTime toLocalTime()", clock),
        ],
        ..Listed::PLAIN
    },
];

fn at_offset(of: &[Value]) -> Result<crate::time::Seconds, crate::fault::Fault> {
    let local = time(of, 0)?.local().ok_or_else(null)?;
    let offset = time(of, 1)?.offset().ok_or_else(null)?;
    Ok(local.instant(offset))
}

pub(super) fn clock(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    let nanos = time(of, 0)?.clock().ok_or_else(null)?;
    Ok(kept(Time::Clock(nanos)))
}

pub(super) fn date(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    let day = time(of, 0)?.day().ok_or_else(null)?;
    Ok(kept(Time::Date(day)))
}

pub(super) fn local(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    let local = time(of, 0)?.local().ok_or_else(null)?;
    Ok(kept(Time::Local(local)))
}

pub(super) fn offset(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    let offset = time(of, 0)?.offset().ok_or_else(null)?;
    Ok(kept(Time::Zone(crate::time::Zone::Fixed(offset))))
}

pub(super) fn to_instant(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    instant(time(of, 0)?, "Instant").map(|at| kept(Time::Instant(at)))
}

pub(super) fn epoch_second(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    instant(time(of, 0)?, "Instant").map(|at| Value::Long(at.seconds))
}

/// An `int` among what a method got, as a `long`.
pub(super) fn number(of: &[Value], at: usize) -> Result<i64, crate::fault::Fault> {
    long(of, at)
}
