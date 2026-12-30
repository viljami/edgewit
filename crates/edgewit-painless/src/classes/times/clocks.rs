//! `LocalTime`.

use super::{
    CLOCKED, MOVED, Time, compared, dates, formats, is_after, is_before, kept, parents::number,
    time, with,
};
use crate::{
    classes::Listed,
    fault::null,
    time::{DAY, Field, Local, SECOND, change, read::Reader},
    value::Value,
};

pub(in crate::classes) const CLASSES: &[Listed] = &[Listed {
    name: "java.time.LocalTime",
    is: &["Temporal", "TemporalAdjuster", "Comparable"],
    shares: &[CLOCKED, MOVED],
    has: &[
        ("LocalDateTime atDate(LocalDate)", |_, of| {
            let nanos = time(of, 0)?.clock().ok_or_else(null)?;
            let day = time(of, 1)?.day().ok_or_else(null)?;
            Ok(kept(Time::Local(Local { day, nanos })))
        }),
        ("int compareTo(LocalTime)", compared),
        ("String format(DateTimeFormatter)", formats::written),
        ("static LocalTime from(TemporalAccessor)", |_, of| {
            let nanos = time(of, 0)?.clock();
            let nanos = nanos.ok_or_else(|| dates::lacks(&of[0], "LocalTime"))?;
            Ok(kept(Time::Clock(nanos)))
        }),
        ("boolean isAfter(LocalTime)", is_after),
        ("boolean isBefore(LocalTime)", is_before),
        ("static LocalTime of(int,int)", numbers),
        ("static LocalTime of(int,int,int)", numbers),
        ("static LocalTime of(int,int,int,int)", numbers),
        ("static LocalTime ofNanoOfDay(long)", |_, of| {
            let nanos = Field::NanoOfDay.check(number(of, 0)?)?;
            Ok(kept(Time::Clock(nanos)))
        }),
        ("static LocalTime ofSecondOfDay(long)", |_, of| {
            let seconds = Field::SecondOfDay.check(number(of, 0)?)?;
            Ok(kept(Time::Clock(seconds * SECOND)))
        }),
        ("static LocalTime parse(CharSequence)", |_, of| {
            let text = formats::text(of)?;
            let nanos = Reader::new(&text).whole_clock()?;
            Ok(kept(Time::Clock(nanos)))
        }),
        (
            "static LocalTime parse(CharSequence,DateTimeFormatter)",
            |run, of| formats::read(run, of, "LocalTime"),
        ),
        ("long toNanoOfDay()", |_, of| {
            time(of, 0)?.part(Field::NanoOfDay).map(Value::Long)
        }),
        ("int toSecondOfDay()", |_, of| {
            let seconds = time(of, 0)?.part(Field::SecondOfDay)?;
            change::to_int(seconds).map(Value::Int)
        }),
        ("LocalTime withNano(int)", |run, of| {
            with(run, of, Field::NanoOfSecond)
        }),
    ],
    constants: &[
        ("LocalTime MAX", || kept(Time::Clock(DAY - 1))),
        ("LocalTime MIDNIGHT", || kept(Time::Clock(0))),
        ("LocalTime MIN", || kept(Time::Clock(0))),
        ("LocalTime NOON", || kept(Time::Clock(DAY / 2))),
    ],
    ..Listed::PLAIN
}];

fn numbers(_: &mut crate::run::Run<'_>, of: &[Value]) -> crate::classes::Done {
    dates::clock(of, 0, of.len()).map(|nanos| kept(Time::Clock(nanos)))
}
