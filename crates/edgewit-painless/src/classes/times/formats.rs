//! `DateTimeFormatter`: how dates and times are written and read as text.
//!
//! The formats of ISO 8601 are known here; patterns are left to whoever runs the script.

use std::sync::Arc;

use super::{Time, kept, time};
use crate::{
    classes::{Done, Listed, given},
    fault::{Fault, null, thrown},
    run::Run,
    time::{
        Field, Form, Format, Zone, offset_text, read,
        read::Reader,
        unsupported,
        zoned::{in_zone, of_local, zone},
    },
    value::Value,
};

/// The first text that a method got.
pub(super) fn text(of: &[Value]) -> Result<Arc<str>, Fault> {
    given::text(of, 0)
}

fn format(of: &[Value], at: usize) -> Result<&Format, Fault> {
    match time(of, at)? {
        Time::Format(format) => Ok(format),
        _ => Err(null()),
    }
}

fn plain(form: Form) -> Format {
    Format {
        form,
        locale: "".into(),
        zone: None,
    }
}

fn of_pattern(run: &mut Run<'_>, of: &[Value]) -> Done {
    let pattern = text(of)?;
    let locale = match of.get(1) {
        Some(_) => locale(of, 1)?,
        None => "en".into(),
    };
    run.help(
        "time.pattern",
        &[Value::Text(pattern.clone()), Value::Text(locale.clone())],
    )?;
    Ok(kept(Time::Format(Format {
        locale,
        ..plain(Form::Pattern(pattern))
    })))
}

fn locale(of: &[Value], at: usize) -> Result<Arc<str>, Fault> {
    match time(of, at)? {
        Time::Locale(tag) => Ok(tag.clone()),
        _ => Err(null()),
    }
}

/// `date.format(formatter)`
pub(super) fn written(run: &mut Run<'_>, of: &[Value]) -> Done {
    write(run, time(of, 0)?, format(of, 1)?).map(Value::text)
}

fn write(run: &mut Run<'_>, of: &Time, format: &Format) -> Result<String, Fault> {
    let moved = match (&format.zone, of.instant()) {
        (Some(zone), Some(at)) => Some(in_zone(run, at, zone.clone())?),
        _ => None,
    };
    let of = moved.as_ref().unwrap_or(of);
    match &format.form {
        Form::Named(name) => by_name(of, name),
        Form::Pattern(pattern) => {
            let given = [
                Value::Text(pattern.clone()),
                Value::Text(format.locale.clone()),
                kept(of.clone()),
            ];
            let text = run.help("time.format", &given)?;
            Ok(crate::value::show(&text))
        }
    }
}

fn day(of: &Time) -> Result<String, Fault> {
    let day = of.part(Field::Year).and_then(|_| of.day().ok_or_else(null));
    Ok(crate::time::text(&Time::Date(day?)))
}

/// `10:15:30.5`: with seconds, and with as much of a fraction as there is.
fn clock(of: &Time) -> Result<String, Fault> {
    let part = |field: Field| of.part(field);
    let mut text = format!(
        "{:02}:{:02}:{:02}",
        part(Field::HourOfDay)?,
        part(Field::MinuteOfHour)?,
        part(Field::SecondOfMinute)?
    );
    let nanos = part(Field::NanoOfSecond)?;
    if nanos > 0 {
        let fraction = format!("{nanos:09}");
        text.push('.');
        text.push_str(fraction.trim_end_matches('0'));
    }
    Ok(text)
}

fn offset(of: &Time) -> Result<String, Fault> {
    let offset = of.offset();
    let offset = offset.ok_or_else(|| unsupported("field", Field::OffsetSeconds.shown()))?;
    Ok(offset_text(offset))
}

/// `[Europe/Helsinki]`, if the zone has a name.
fn region(of: &Time) -> String {
    match of {
        Time::Zoned(.., Zone::Named(name)) => format!("[{name}]"),
        _ => String::new(),
    }
}

fn by_name(of: &Time, name: &str) -> Result<String, Fault> {
    let maybe_offset = || offset(of).unwrap_or_default();
    Ok(match name {
        "ISO_LOCAL_DATE" => day(of)?,
        "ISO_LOCAL_TIME" => clock(of)?,
        "ISO_LOCAL_DATE_TIME" => format!("{}T{}", day(of)?, clock(of)?),
        "ISO_OFFSET_DATE" => day(of)? + &offset(of)?,
        "ISO_OFFSET_TIME" => clock(of)? + &offset(of)?,
        "ISO_OFFSET_DATE_TIME" => format!("{}T{}{}", day(of)?, clock(of)?, offset(of)?),
        "ISO_ZONED_DATE_TIME" => {
            let local = format!("{}T{}", day(of)?, clock(of)?);
            local + &offset(of)? + &region(of)
        }
        "ISO_DATE" => day(of)? + &maybe_offset(),
        "ISO_TIME" => clock(of)? + &maybe_offset(),
        "ISO_DATE_TIME" => {
            let local = format!("{}T{}", day(of)?, clock(of)?);
            local + &maybe_offset() + &region(of)
        }
        "ISO_INSTANT" => {
            let at = of.instant();
            let at = at.ok_or_else(|| unsupported("field", Field::InstantSeconds.shown()))?;
            crate::time::text(&Time::Instant(at))
        }
        "BASIC_ISO_DATE" => day(of)?.replace('-', "") + &maybe_offset().replace(':', ""),
        "ISO_ORDINAL_DATE" => {
            let (year, day) = (of.part(Field::Year)?, of.part(Field::DayOfYear)?);
            format!("{year:04}-{day:03}{}", maybe_offset())
        }
        "ISO_WEEK_DATE" => {
            let year = of.part(Field::WeekBasedYear)?;
            let week = of.part(Field::WeekOfWeekBasedYear)?;
            let weekday = of.part(Field::DayOfWeek)?;
            format!("{year:04}-W{week:02}-{weekday}{}", maybe_offset())
        }
        _ => rfc_1123(of)?,
    })
}

/// `Tue, 3 Jun 2008 11:05:30 GMT`
fn rfc_1123(of: &Time) -> Result<String, Fault> {
    let first_letters = |of: &Time| {
        let name = of.named().map_or("", |(name, _)| name);
        name[..1].to_owned() + &name[1..3].to_lowercase()
    };
    let weekday = first_letters(&Time::Weekday(of.part(Field::DayOfWeek)?));
    let month = first_letters(&Time::Month(of.part(Field::MonthOfYear)?));
    let (day, year) = (of.part(Field::DayOfMonth)?, of.part(Field::Year)?);
    let clock = clock(of)?;
    let offset = match offset(of)?.as_str() {
        "Z" => "GMT".to_owned(),
        offset => offset.replace(':', ""),
    };
    Ok(format!(
        "{weekday}, {day} {month} {year:04} {} {offset}",
        &clock[..8]
    ))
}

/// `ZonedDateTime.parse(text)`
pub(super) fn zoned(run: &mut Run<'_>, text: &str) -> Done {
    let (local, offset, name) = Reader::new(text).whole_offset(false, true)?;
    let Some(name) = name else {
        return Ok(kept(Time::Zoned(local, offset, Zone::Fixed(offset))));
    };
    let zone =
        zone(run, name).map_err(|_| read::wrong_at(text, text.find('[').unwrap_or(0) + 1))?;
    in_zone(run, local.instant(offset), zone).map(kept)
}

/// `LocalDate.parse(text, formatter)`: the text as one of the class `wanted`.
pub(super) fn read(run: &mut Run<'_>, of: &[Value], wanted: &str) -> Done {
    let (text, format) = (text(of)?, format(of, 1)?);
    let found = parsed(run, &text, format)?;
    let given = match wanted {
        "LocalDate" => found.day().map(Time::Date),
        "LocalTime" => found.clock().map(Time::Clock),
        "LocalDateTime" => found.local().map(Time::Local),
        "OffsetDateTime" => {
            let local = found.local().zip(found.offset());
            local.map(|(local, offset)| Time::Offset(local, offset))
        }
        _ => match found.clone() {
            Time::Offset(local, offset) => Some(Time::Zoned(local, offset, Zone::Fixed(offset))),
            zoned @ Time::Zoned(..) => Some(zoned),
            _ => None,
        },
    };
    given.map(kept).ok_or_else(|| {
        let zone = found.zone().map(|zone| crate::time::text(&Time::Zone(zone)));
        let zone = zone.map_or_else(String::new, |zone| format!(",{zone}"));
        let resolved = found.local().map_or_else(
            || crate::time::text(&found),
            |local| crate::time::text(&Time::Local(local)),
        );
        let why = format!(
            "Unable to obtain {wanted} from TemporalAccessor: {{}},ISO{zone} resolved to {resolved} of type java.time.format.Parsed"
        );
        read::unfit(&text, &why)
    })
}

fn parsed(run: &mut Run<'_>, text: &Arc<str>, format: &Format) -> Result<Time, Fault> {
    let found = match &format.form {
        Form::Named(name) => named(run, text, name)?,
        Form::Pattern(pattern) => {
            let given = [
                Value::Text(pattern.clone()),
                Value::Text(format.locale.clone()),
                Value::Text(text.clone()),
            ];
            time(&[run.help("time.parse", &given)?], 0)?.clone()
        }
    };
    match (&found, &format.zone) {
        (Time::Local(local), Some(zone)) => of_local(run, *local, zone.clone(), None),
        (_, Some(zone)) if let Some(at) = found.instant() => in_zone(run, at, zone.clone()),
        _ => Ok(found),
    }
}

fn named(run: &mut Run<'_>, text: &str, name: &str) -> Result<Time, Fault> {
    let zoned = |run: &mut Run<'_>| {
        let zoned = zoned(run, text)?;
        time(&[zoned], 0).cloned()
    };
    match name {
        "ISO_LOCAL_DATE" | "ISO_DATE" => Reader::new(text).whole_date().map(Time::Date),
        "ISO_LOCAL_TIME" | "ISO_TIME" => Reader::new(text).whole_clock().map(Time::Clock),
        "ISO_LOCAL_DATE_TIME" => Reader::new(text).whole_local().map(Time::Local),
        "ISO_OFFSET_DATE_TIME" => {
            let (local, offset, _) = Reader::new(text).whole_offset(false, false)?;
            Ok(Time::Offset(local, offset))
        }
        "ISO_ZONED_DATE_TIME" => zoned(run),
        "ISO_DATE_TIME" => match Reader::new(text).whole_local() {
            Ok(local) => Ok(Time::Local(local)),
            Err(_) => zoned(run),
        },
        "ISO_INSTANT" => {
            let (local, offset, _) = Reader::new(text).whole_offset(true, false)?;
            Ok(Time::Instant(local.instant(offset)))
        }
        _ => {
            let why = format!("Edgewit does not read dates with [DateTimeFormatter.{name}]");
            Err(thrown("UnsupportedOperationException", why))
        }
    }
}

macro_rules! by_name {
    ($($name:literal),*) => {
        &[$((concat!("DateTimeFormatter ", $name), || {
            kept(Time::Format(plain(Form::Named($name))))
        })),*]
    };
}

pub(in crate::classes) const CLASSES: &[Listed] = &[Listed {
    name: "java.time.format.DateTimeFormatter",
    has: &[
        ("String format(TemporalAccessor)", |run, of| {
            write(run, time(of, 1)?, format(of, 0)?).map(Value::text)
        }),
        ("Locale getLocale()", |_, of| {
            Ok(kept(Time::Locale(format(of, 0)?.locale.clone())))
        }),
        ("ZoneId getZone()", |_, of| {
            let zone = format(of, 0)?.zone.clone();
            Ok(zone.map_or(Value::Null, |zone| kept(Time::Zone(zone))))
        }),
        ("static DateTimeFormatter ofPattern(String)", of_pattern),
        (
            "static DateTimeFormatter ofPattern(String,Locale)",
            of_pattern,
        ),
        ("TemporalAccessor parse(CharSequence)", |run, of| {
            let text = given::text(of, 1)?;
            parsed(run, &text, format(of, 0)?).map(kept)
        }),
        ("DateTimeFormatter withLocale(Locale)", |_, of| {
            Ok(kept(Time::Format(Format {
                locale: locale(of, 1)?,
                ..format(of, 0)?.clone()
            })))
        }),
        ("DateTimeFormatter withZone(ZoneId)", |_, of| {
            let zone = match &of[1] {
                Value::Null => None,
                _ => time(of, 1)?.zone(),
            };
            Ok(kept(Time::Format(Format {
                zone,
                ..format(of, 0)?.clone()
            })))
        }),
    ],
    constants: by_name!(
        "BASIC_ISO_DATE",
        "ISO_DATE",
        "ISO_DATE_TIME",
        "ISO_INSTANT",
        "ISO_LOCAL_DATE",
        "ISO_LOCAL_DATE_TIME",
        "ISO_LOCAL_TIME",
        "ISO_OFFSET_DATE",
        "ISO_OFFSET_DATE_TIME",
        "ISO_OFFSET_TIME",
        "ISO_ORDINAL_DATE",
        "ISO_TIME",
        "ISO_WEEK_DATE",
        "ISO_ZONED_DATE_TIME",
        "RFC_1123_DATE_TIME"
    ),
    ..Listed::PLAIN
}];
