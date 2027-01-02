//! `LocalDate` and `LocalDateTime`.

use super::{CLOCKED, DATED, MOVED, Time, formats, kept, parents, parents::number, time};
use crate::{
    classes::{Done, Listed},
    fault::{Fault, null},
    time::{
        Field, Local, Zone, civil,
        civil::Civil,
        read::{Reader, checked_clock},
        until,
        zoned::{in_zone, moved, of_local},
    },
    value::{Object, Value, class_of, show},
};

/// The date and time from the numbers that begin at `from`, of which seconds and nanoseconds may be missing.
pub(super) fn of_numbers(of: &[Value], from: usize, to: usize) -> Result<Local, Fault> {
    let day = civil_day(of, from)?;
    Ok(Local {
        day,
        nanos: clock(of, from + 3, to)?,
    })
}

fn civil_day(of: &[Value], from: usize) -> Result<i64, Fault> {
    Civil::checked(
        number(of, from)?,
        number(of, from + 1)?,
        number(of, from + 2)?,
    )
    .map(Civil::days)
}

/// The time of day from the numbers between `from` and `to`.
pub(super) fn clock(of: &[Value], from: usize, to: usize) -> Result<i64, Fault> {
    let mut parts = [0; 4];
    for (part, at) in parts.iter_mut().zip(from..to) {
        *part = number(of, at)?;
    }
    checked_clock(parts)
}

/// Joins the date and the time of day that a method got.
pub(super) fn joined(of: &[Value]) -> Result<Local, Fault> {
    let (day, nanos) = (time(of, 0)?.day(), time(of, 1)?.clock());
    Ok(Local {
        day: day.ok_or_else(null)?,
        nanos: nanos.ok_or_else(null)?,
    })
}

/// The refusal of something that has no `what`.
pub(super) fn lacks(of: &Value, what: &str) -> Fault {
    match of {
        Value::Object(object) if let Object::Time(time) = &**object => time.lacks(what),
        Value::Null => null(),
        _ => crate::time::invalid(format!(
            "Unable to obtain {what} from TemporalAccessor: {} of type {}",
            show(of),
            class_of(of)
        )),
    }
}

/// The zone that a method got.
pub(super) fn zone(of: &[Value], at: usize) -> Result<Zone, Fault> {
    time(of, at)?.zone().ok_or_else(null)
}

const MIDNIGHT: i64 = 0;

fn at_time(of: &[Value], nanos: i64) -> Done {
    let day = time(of, 0)?.day().ok_or_else(null)?;
    Ok(kept(Time::Local(Local { day, nanos })))
}

/// The last moment that Java knows.
pub(super) fn latest() -> Local {
    Local {
        day: Field::EpochDay.range().1,
        nanos: crate::time::DAY - 1,
    }
}

pub(super) fn earliest() -> Local {
    Local {
        day: Field::EpochDay.range().0,
        nanos: MIDNIGHT,
    }
}

pub(in crate::classes) const CLASSES: &[Listed] = &[
    Listed {
        name: "java.time.LocalDate",
        is: &["ChronoLocalDate"],
        shares: &[DATED, MOVED],
        has: &[
            ("LocalDateTime atStartOfDay()", |_, of| {
                at_time(of, MIDNIGHT)
            }),
            ("ZonedDateTime atStartOfDay(ZoneId)", |run, of| {
                let day = time(of, 0)?.day().ok_or_else(null)?;
                let local = Local {
                    day,
                    nanos: MIDNIGHT,
                };
                of_local(run, local, zone(of, 1)?, None).map(kept)
            }),
            ("LocalDateTime atTime(LocalTime)", |_, of| {
                joined(of).map(|local| kept(Time::Local(local)))
            }),
            ("LocalDateTime atTime(int,int)", |_, of| {
                at_time(of, clock(of, 1, 3)?)
            }),
            ("LocalDateTime atTime(int,int,int)", |_, of| {
                at_time(of, clock(of, 1, 4)?)
            }),
            ("LocalDateTime atTime(int,int,int,int)", |_, of| {
                at_time(of, clock(of, 1, 5)?)
            }),
            ("static LocalDate from(TemporalAccessor)", |_, of| {
                let day = time(of, 0)?.day();
                let day = day.ok_or_else(|| lacks(&of[0], "LocalDate"))?;
                Ok(kept(Time::Date(day)))
            }),
            ("static LocalDate of(int,int,int)", |_, of| {
                Ok(kept(Time::Date(civil_day(of, 0)?)))
            }),
            ("static LocalDate ofEpochDay(long)", |_, of| {
                let day = Field::EpochDay.check(number(of, 0)?)?;
                Ok(kept(Time::Date(day)))
            }),
            ("static LocalDate ofYearDay(int,int)", |_, of| {
                let day = civil::of_year(number(of, 0)?, number(of, 1)?)?;
                Ok(kept(Time::Date(day)))
            }),
            ("static LocalDate parse(CharSequence)", |_, of| {
                let text = formats::text(of)?;
                let day = Reader::new(&text).whole_date()?;
                Ok(kept(Time::Date(day)))
            }),
            (
                "static LocalDate parse(CharSequence,DateTimeFormatter)",
                |run, of| formats::read(run, of, "LocalDate"),
            ),
            ("Period until(ChronoLocalDate)", |_, of| {
                let (from, to) = (time(of, 0)?.day(), time(of, 1)?.day());
                let period = until::period(from.ok_or_else(null)?, to.ok_or_else(null)?)?;
                Ok(kept(Time::Period(period)))
            }),
        ],
        constants: &[
            ("LocalDate MAX", || {
                kept(Time::Date(Field::EpochDay.range().1))
            }),
            ("LocalDate MIN", || {
                kept(Time::Date(Field::EpochDay.range().0))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.LocalDateTime",
        is: &["ChronoLocalDateTime"],
        shares: &[DATED, CLOCKED, MOVED],
        has: &[
            ("OffsetDateTime atOffset(ZoneOffset)", |_, of| {
                let local = time(of, 0)?.local().ok_or_else(null)?;
                let offset = time(of, 1)?.offset().ok_or_else(null)?;
                Ok(kept(Time::Offset(local, offset)))
            }),
            ("ZonedDateTime atZone(ZoneId)", |run, of| {
                let local = time(of, 0)?.local().ok_or_else(null)?;
                of_local(run, local, zone(of, 1)?, None).map(kept)
            }),
            ("static LocalDateTime from(TemporalAccessor)", |_, of| {
                let local = time(of, 0)?.local();
                let local = local.ok_or_else(|| lacks(&of[0], "LocalDateTime"))?;
                Ok(kept(Time::Local(local)))
            }),
            ("static LocalDateTime of(LocalDate,LocalTime)", |_, of| {
                joined(of).map(|local| kept(Time::Local(local)))
            }),
            ("static LocalDateTime of(int,int,int,int,int)", numbers),
            ("static LocalDateTime of(int,int,int,int,int,int)", numbers),
            (
                "static LocalDateTime of(int,int,int,int,int,int,int)",
                numbers,
            ),
            (
                "static LocalDateTime ofEpochSecond(long,int,ZoneOffset)",
                |_, of| {
                    let offset = time(of, 2)?.offset().ok_or_else(null)?;
                    let nanos = Field::NanoOfSecond.check(number(of, 1)?)?;
                    let local = Local::of(moved(number(of, 0)?, offset)?, nanos);
                    Field::EpochDay.check(local.day)?;
                    Ok(kept(Time::Local(local)))
                },
            ),
            (
                "static LocalDateTime ofInstant(Instant,ZoneId)",
                |run, of| {
                    let at = time(of, 0)?.instant().ok_or_else(null)?;
                    let zoned = in_zone(run, at, zone(of, 1)?)?;
                    Ok(kept(Time::Local(zoned.local().ok_or_else(null)?)))
                },
            ),
            ("static LocalDateTime parse(CharSequence)", |_, of| {
                let text = formats::text(of)?;
                let local = Reader::new(&text).whole_local()?;
                Ok(kept(Time::Local(local)))
            }),
            (
                "static LocalDateTime parse(CharSequence,DateTimeFormatter)",
                |run, of| formats::read(run, of, "LocalDateTime"),
            ),
            ("LocalDate toLocalDate()", parents::date),
        ],
        constants: &[
            ("LocalDateTime MAX", || kept(Time::Local(latest()))),
            ("LocalDateTime MIN", || kept(Time::Local(earliest()))),
        ],
        ..Listed::PLAIN
    },
];

fn numbers(_: &mut crate::run::Run<'_>, of: &[Value]) -> Done {
    of_numbers(of, 0, of.len()).map(|local| kept(Time::Local(local)))
}
