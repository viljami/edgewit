//! `ZonedDateTime`, `OffsetDateTime`, `Instant` and `java.util.Date`.

use std::cell::Cell;

use super::{
    CLOCKED, DATED, MOVED, Time, compared,
    dates::{earliest, joined, lacks, latest, of_numbers, zone},
    formats, is_after, is_before, is_equal, kept, moved, parents,
    parents::number,
    time, unit, weekday, with,
    zones::FARTHEST,
};
use crate::{
    classes::{Done, Listed},
    fault::{Fault, null},
    run::Run,
    time::{
        Field, Local, Seconds, Unit, Zone, change, invalid,
        read::Reader,
        zoned::{at_overlap, in_zone, of_local, offset_at},
    },
    value::Value,
};

fn local(of: &[Value], at: usize) -> Result<Local, Fault> {
    time(of, at)?.local().ok_or_else(null)
}

fn offset(of: &[Value], at: usize) -> Result<i32, Fault> {
    time(of, at)?.offset().ok_or_else(null)
}

fn at(of: &[Value], at: usize) -> Result<Seconds, Fault> {
    time(of, at)?.instant().ok_or_else(null)
}

/// The time at the same instant with the offset `seconds`.
fn with_offset(at: Seconds, seconds: i32) -> Result<Time, Fault> {
    let whole = crate::time::zoned::moved(at.seconds, seconds)?;
    let local = Local::of(whole, at.nanos);
    Field::EpochDay.check(local.day)?;
    Ok(Time::Offset(local, seconds))
}

fn in_a_zone(run: &mut Run<'_>, of: &[Value]) -> Done {
    in_zone(run, at(of, 0)?, zone(of, 1)?).map(kept)
}

fn as_local_of_zone(run: &mut Run<'_>, of: &[Value]) -> Done {
    let preferred = time(of, 0)?.offset();
    of_local(run, local(of, 0)?, zone(of, 1)?, preferred).map(kept)
}

const ZONED: Listed = Listed {
    name: "java.time.ZonedDateTime",
    is: &["ChronoZonedDateTime"],
    shares: &[DATED, CLOCKED, MOVED],
    has: &[
        ("DayOfWeek getDayOfWeekEnum()", weekday),
        (
            "static ZonedDateTime from(TemporalAccessor)",
            |_, of| match time(of, 0)? {
                zoned @ Time::Zoned(..) => Ok(kept(zoned.clone())),
                Time::Offset(local, offset) => {
                    Ok(kept(Time::Zoned(*local, *offset, Zone::Fixed(*offset))))
                }
                _ => Err(lacks(&of[0], "ZonedDateTime")),
            },
        ),
        (
            "static ZonedDateTime of(LocalDateTime,ZoneId)",
            |run, of| of_local(run, local(of, 0)?, zone(of, 1)?, None).map(kept),
        ),
        (
            "static ZonedDateTime of(LocalDate,LocalTime,ZoneId)",
            |run, of| of_local(run, joined(of)?, zone(of, 2)?, None).map(kept),
        ),
        (
            "static ZonedDateTime of(int,int,int,int,int,int,int,ZoneId)",
            |run, of| of_local(run, of_numbers(of, 0, 7)?, zone(of, 7)?, None).map(kept),
        ),
        ("static ZonedDateTime ofInstant(Instant,ZoneId)", in_a_zone),
        (
            "static ZonedDateTime ofInstant(LocalDateTime,ZoneOffset,ZoneId)",
            |run, of| {
                let at = local(of, 0)?.instant(offset(of, 1)?);
                in_zone(run, at, zone(of, 2)?).map(kept)
            },
        ),
        (
            "static ZonedDateTime ofLocal(LocalDateTime,ZoneId,ZoneOffset)",
            |run, of| {
                let preferred = of[2..].iter().find(|offset| !offset.is_null());
                let preferred = preferred.map(|_| offset(of, 2)).transpose()?;
                of_local(run, local(of, 0)?, zone(of, 1)?, preferred).map(kept)
            },
        ),
        (
            "static ZonedDateTime ofStrict(LocalDateTime,ZoneOffset,ZoneId)",
            |run, of| {
                let (local, offset, zone) = (local(of, 0)?, offset(of, 1)?, zone(of, 2)?);
                if offset_at(run, &zone, local.instant(offset).seconds)? == offset {
                    return Ok(kept(Time::Zoned(local, offset, zone)));
                }
                let [local, offset, zone] = [
                    Time::Local(local),
                    Time::Zone(Zone::Fixed(offset)),
                    Time::Zone(zone),
                ]
                .map(|part| crate::time::text(&part));
                Err(invalid(format!(
                    "ZoneOffset '{offset}' is not valid for LocalDateTime '{local}' in zone '{zone}'"
                )))
            },
        ),
        ("static ZonedDateTime parse(CharSequence)", |run, of| {
            let text = formats::text(of)?;
            formats::zoned(run, &text)
        }),
        (
            "static ZonedDateTime parse(CharSequence,DateTimeFormatter)",
            |run, of| formats::read(run, of, "ZonedDateTime"),
        ),
        ("LocalDate toLocalDate()", parents::date),
        ("LocalDateTime toLocalDateTime()", parents::local),
        ("OffsetDateTime toOffsetDateTime()", |_, of| {
            Ok(kept(Time::Offset(local(of, 0)?, offset(of, 0)?)))
        }),
        ("ZonedDateTime withEarlierOffsetAtOverlap()", |run, of| {
            at_overlap(run, time(of, 0)?, false).map(kept)
        }),
        ("ZonedDateTime withLaterOffsetAtOverlap()", |run, of| {
            at_overlap(run, time(of, 0)?, true).map(kept)
        }),
        ("ZonedDateTime withFixedOffsetZone()", |_, of| {
            let offset = offset(of, 0)?;
            Ok(kept(Time::Zoned(
                local(of, 0)?,
                offset,
                Zone::Fixed(offset),
            )))
        }),
        ("ZonedDateTime withNano(int)", |run, of| {
            with(run, of, Field::NanoOfSecond)
        }),
        ("ZonedDateTime withZoneSameInstant(ZoneId)", in_a_zone),
        ("ZonedDateTime withZoneSameLocal(ZoneId)", as_local_of_zone),
    ],
    ..Listed::PLAIN
};

const OFFSET: Listed = Listed {
    name: "java.time.OffsetDateTime",
    is: &["Temporal", "TemporalAdjuster", "Comparable"],
    shares: &[DATED, CLOCKED, MOVED],
    has: &[
        ("ZonedDateTime atZoneSameInstant(ZoneId)", in_a_zone),
        ("ZonedDateTime atZoneSimilarLocal(ZoneId)", as_local_of_zone),
        ("int compareTo(OffsetDateTime)", compared),
        ("String format(DateTimeFormatter)", formats::written),
        (
            "static OffsetDateTime from(TemporalAccessor)",
            |_, of| match (time(of, 0)?.local(), time(of, 0)?.offset()) {
                (Some(local), Some(offset)) => Ok(kept(Time::Offset(local, offset))),
                _ => Err(lacks(&of[0], "OffsetDateTime")),
            },
        ),
        ("ZoneOffset getOffset()", parents::offset),
        ("boolean isAfter(OffsetDateTime)", is_after),
        ("boolean isBefore(OffsetDateTime)", is_before),
        ("boolean isEqual(OffsetDateTime)", is_equal),
        (
            "static OffsetDateTime of(LocalDateTime,ZoneOffset)",
            |_, of| Ok(kept(Time::Offset(local(of, 0)?, offset(of, 1)?))),
        ),
        (
            "static OffsetDateTime of(LocalDate,LocalTime,ZoneOffset)",
            |_, of| Ok(kept(Time::Offset(joined(of)?, offset(of, 2)?))),
        ),
        (
            "static OffsetDateTime of(int,int,int,int,int,int,int,ZoneOffset)",
            |_, of| Ok(kept(Time::Offset(of_numbers(of, 0, 7)?, offset(of, 7)?))),
        ),
        (
            "static OffsetDateTime ofInstant(Instant,ZoneId)",
            |run, of| {
                let at = at(of, 0)?;
                let offset = offset_at(run, &zone(of, 1)?, at.seconds)?;
                with_offset(at, offset).map(kept)
            },
        ),
        ("static OffsetDateTime parse(CharSequence)", |_, of| {
            let text = formats::text(of)?;
            let (local, offset, _) = Reader::new(&text).whole_offset(false)?;
            Ok(kept(Time::Offset(local, offset)))
        }),
        (
            "static OffsetDateTime parse(CharSequence,DateTimeFormatter)",
            |run, of| formats::read(run, of, "OffsetDateTime"),
        ),
        ("long toEpochSecond()", parents::epoch_second),
        ("Instant toInstant()", parents::to_instant),
        ("LocalDate toLocalDate()", parents::date),
        ("LocalDateTime toLocalDateTime()", parents::local),
        ("LocalTime toLocalTime()", parents::clock),
        ("ZonedDateTime toZonedDateTime()", |_, of| {
            let offset = offset(of, 0)?;
            Ok(kept(Time::Zoned(
                local(of, 0)?,
                offset,
                Zone::Fixed(offset),
            )))
        }),
        ("OffsetDateTime withNano(int)", |run, of| {
            with(run, of, Field::NanoOfSecond)
        }),
        (
            "OffsetDateTime withOffsetSameInstant(ZoneOffset)",
            |_, of| with_offset(at(of, 0)?, offset(of, 1)?).map(kept),
        ),
        ("OffsetDateTime withOffsetSameLocal(ZoneOffset)", |_, of| {
            Ok(kept(Time::Offset(local(of, 0)?, offset(of, 1)?)))
        }),
    ],
    constants: &[
        ("OffsetDateTime MAX", || {
            kept(Time::Offset(latest(), -FARTHEST))
        }),
        ("OffsetDateTime MIN", || {
            kept(Time::Offset(earliest(), FARTHEST))
        }),
    ],
    ..Listed::PLAIN
};

fn instant(seconds: i64, nanos: i128) -> Done {
    let whole = i128::from(seconds) * i128::from(crate::time::SECOND) + nanos;
    change::checked(Seconds::of(whole)?).map(|at| kept(Time::Instant(at)))
}

const INSTANT: Listed = Listed {
    name: "java.time.Instant",
    is: &["Temporal", "TemporalAdjuster", "Comparable"],
    shares: &[MOVED],
    has: &[
        ("OffsetDateTime atOffset(ZoneOffset)", |_, of| {
            with_offset(at(of, 0)?, offset(of, 1)?).map(kept)
        }),
        ("ZonedDateTime atZone(ZoneId)", in_a_zone),
        ("int compareTo(Instant)", compared),
        ("static Instant from(TemporalAccessor)", |_, of| {
            crate::time::until::instant(time(of, 0)?, "Instant").map(|at| kept(Time::Instant(at)))
        }),
        ("long getEpochSecond()", |_, of| {
            Ok(Value::Long(at(of, 0)?.seconds))
        }),
        ("int getNano()", |_, of| {
            change::to_int(at(of, 0)?.nanos).map(Value::Int)
        }),
        ("boolean isAfter(Instant)", is_after),
        ("boolean isBefore(Instant)", is_before),
        ("Instant minusMillis(long)", |run, of| {
            moved(run, of, Unit::Millis, -1)
        }),
        ("Instant minusNanos(long)", |run, of| {
            moved(run, of, Unit::Nanos, -1)
        }),
        ("Instant minusSeconds(long)", |run, of| {
            moved(run, of, Unit::Seconds, -1)
        }),
        ("Instant plusMillis(long)", |run, of| {
            moved(run, of, Unit::Millis, 1)
        }),
        ("Instant plusNanos(long)", |run, of| {
            moved(run, of, Unit::Nanos, 1)
        }),
        ("Instant plusSeconds(long)", |run, of| {
            moved(run, of, Unit::Seconds, 1)
        }),
        ("static Instant ofEpochSecond(long)", |_, of| {
            instant(number(of, 0)?, 0)
        }),
        ("static Instant ofEpochSecond(long,long)", |_, of| {
            instant(number(of, 0)?, number(of, 1)?.into())
        }),
        ("static Instant ofEpochMilli(long)", |_, of| {
            Ok(kept(Time::Instant(Seconds::of_millis(number(of, 0)?))))
        }),
        ("static Instant parse(CharSequence)", |_, of| {
            let text = formats::text(of)?;
            let at = Reader::new(&text).whole_instant()?;
            Ok(kept(Time::Instant(at)))
        }),
        ("long toEpochMilli()", |_, of| {
            at(of, 0)?.millis().map(Value::Long)
        }),
        ("Instant truncatedTo(TemporalUnit)", |run, of| {
            change::truncated(run, time(of, 0)?, unit(of, 1)?).map(kept)
        }),
    ],
    constants: &[
        ("Instant EPOCH", || {
            kept(Time::Instant(Seconds {
                seconds: 0,
                nanos: 0,
            }))
        }),
        ("Instant MAX", || {
            kept(Time::Instant(Seconds {
                seconds: *change::INSTANTS.end(),
                nanos: crate::time::SECOND - 1,
            }))
        }),
        ("Instant MIN", || {
            kept(Time::Instant(Seconds {
                seconds: *change::INSTANTS.start(),
                nanos: 0,
            }))
        }),
    ],
    ..Listed::PLAIN
};

fn old(millis: i64) -> Value {
    kept(Time::Old(Cell::new(millis)))
}

const OLD: Listed = Listed {
    name: "java.util.Date",
    is: &["Comparable"],
    makes: &[
        ("()", |_, _| Ok(old(crate::classes::objects::since().0))),
        ("(long)", |_, of| Ok(old(number(of, 0)?))),
    ],
    has: &[
        ("boolean after(Date)", is_after),
        ("boolean before(Date)", is_before),
        ("def clone()", |_, of| at(of, 0)?.millis().map(old)),
        ("int compareTo(Date)", compared),
        ("static Date from(Instant)", |_, of| {
            at(of, 0)?.millis().map(old)
        }),
        ("long getTime()", |_, of| {
            at(of, 0)?.millis().map(Value::Long)
        }),
        ("void setTime(long)", |_, of| {
            if let Time::Old(millis) = time(of, 0)? {
                millis.set(number(of, 1)?);
            }
            Ok(Value::Null)
        }),
    ],
    ..Listed::PLAIN
};

pub(in crate::classes) const CLASSES: &[Listed] = &[ZONED, OFFSET, INSTANT, OLD];
