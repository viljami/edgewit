//! What dates in scripts need to know of time zones, of patterns and of languages.

use std::cell::RefCell;

use edgewit_painless::{
    classes::Done,
    fault::{Fault, null, thrown},
    time::{Local, Time, Zone as Named, text},
    value::{Object, Value, show},
};

use crate::{
    aggs::zone::Zone,
    error::ErrorKind,
    java_time::{Has, Lacks, Locale, Parts, Pattern, PatternError, Unread},
    moment::{Moment, PER_MILLI},
};

const DAY: i64 = 86_400_000;
const SECOND: i64 = 1000;

/// The names of the time zone database that Java leaves out.
const NO_ZONES: [&str; 7] = [
    "EST",
    "HST",
    "MST",
    "ROC",
    "Factory",
    "localtime",
    "posixrules",
];

/// How many patterns are kept for the next document.
const KEPT: usize = 8;

/// A pattern, its language, and what they were read as.
type Compiled = (String, String, Pattern);

thread_local! {
    static PATTERNS: RefCell<Vec<Compiled>> = const { RefCell::new(Vec::new()) };
}

/// What the function `time.<name>` gives for `of`.
pub(super) fn done(name: &str, of: &[Value]) -> Done {
    match (name, of) {
        ("offset", [id, Value::Long(at)]) => {
            let zone = Zone::parse(&show(id)).ok_or_else(null)?;
            let offset = zone.offset_at(at.saturating_mul(SECOND)) / SECOND;
            i32::try_from(offset).map(Value::Int).map_err(|_| null())
        }
        ("zone", [id]) => {
            let id = show(id);
            let zone = Zone::parsed(&id).map_err(|error| match error.kind {
                ErrorKind::ZoneRulesException => thrown("ZoneRulesException", error.reason),
                _ => thrown("DateTimeException", error.reason),
            })?;
            // Java takes the names as they are written.
            if zone.fixed().is_none() && (zone.id() != id || NO_ZONES.contains(&id.as_str())) {
                let why = format!("Unknown time-zone ID: {id}");
                return Err(thrown("ZoneRulesException", why));
            }
            Ok(Value::text(named(&id, &zone)))
        }
        ("fixed", [zone]) => {
            let fixed = Zone::parse(&show(zone)).and_then(|zone| zone.fixed());
            let seconds = fixed.and_then(|offset| i32::try_from(offset / SECOND).ok());
            Ok(seconds.map_or(Value::Null, Value::Int))
        }
        ("pattern", [pattern, locale]) => with(pattern, locale, |_| Ok(Value::Null)),
        ("format", [pattern, locale, value]) => {
            let value = time(value)?;
            with(pattern, locale, |pattern| {
                written(pattern, value).map(Value::text)
            })
        }
        ("parse", [pattern, locale, text]) => with(pattern, locale, |pattern| {
            let text = show(text);
            let parts = pattern.parts(&text).map_err(|why| unread(&text, why))?;
            read(&text, parts).map(|time| Value::object(Object::Time(time)))
        }),
        ("name", [value, Value::Int(style), locale]) => {
            let (letter, at) = match time(value)? {
                Time::Month(month) => (['M', 'L'], month - 1),
                Time::Weekday(day) => (['E', 'c'], day - 1),
                _ => return Err(null()),
            };
            let width = match style {
                0 | 1 => 4,
                2 | 3 => 3,
                _ => 5,
            };
            let letter = letter[usize::from(style % 2 == 1)];
            let name = usize::try_from(at).ok();
            let name = name.and_then(|at| language(locale).name(letter, width, at));
            Ok(Value::text(name.unwrap_or_default()))
        }
        _ => Err(null()),
    }
}

fn time(of: &Value) -> Result<&Time, Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::Time(time) => Ok(time),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

/// `UTC+02:00` for `UTC+2`, as Java calls it.
fn named(id: &str, zone: &Zone) -> String {
    let prefix = ["UTC", "GMT", "UT"].into_iter().find(|prefix| {
        let rest = id.strip_prefix(prefix);
        rest.is_some_and(|rest| rest.starts_with(['+', '-']))
    });
    match (prefix, zone.fixed()) {
        (Some(prefix), Some(0)) => prefix.to_owned(),
        (Some(prefix), Some(offset)) => {
            let offset = i32::try_from(offset / SECOND).unwrap_or(0);
            format!("{prefix}{}", edgewit_painless::time::offset_text(offset))
        }
        _ => id.to_owned(),
    }
}

/// The language that a tag such as `fi-FI` stands for.
fn language(tag: &Value) -> Locale {
    Locale::of(&show(tag).replace('-', "_"))
}

fn with(pattern: &Value, locale: &Value, use_it: impl FnOnce(&Pattern) -> Done) -> Done {
    let (pattern, tag) = (show(pattern), show(locale));
    PATTERNS.with_borrow_mut(|kept| {
        let is_it = |(own, language, _): &Compiled| *own == pattern && *language == tag;
        let at = if let Some(at) = kept.iter().position(is_it) {
            at
        } else {
            let compiled = Pattern::compile(&pattern, language(locale));
            let compiled = compiled.map_err(|error| refused(&pattern, error))?;
            if kept.len() == KEPT {
                kept.remove(0);
            }
            kept.push((pattern, tag, compiled.smart()));
            kept.len() - 1
        };
        use_it(&kept[at].2)
    })
}

fn refused(pattern: &str, why: PatternError) -> Fault {
    match why {
        PatternError::Invalid(why) => thrown("IllegalArgumentException", why),
        PatternError::Unsupported => {
            let why = format!("Edgewit does not support the date pattern [{pattern}]");
            thrown("UnsupportedOperationException", why)
        }
    }
}

fn written(pattern: &Pattern, of: &Time) -> Result<String, Fault> {
    let has = Has {
        date: of.day().is_some(),
        clock: of.clock().is_some(),
        offset: of.offset().is_some(),
    };
    let pattern = pattern.fitted(has).map_err(|lacks| match lacks {
        Lacks::Field(name) => {
            let why = format!("Unsupported field: {name}");
            thrown("UnsupportedTemporalTypeException", why)
        }
        Lacks::Zone => {
            let why = format!("Unable to extract ZoneId from temporal {}", text(of));
            thrown("DateTimeException", why)
        }
    })?;
    let clock = of.clock().unwrap_or(0);
    let offset = i64::from(of.offset().unwrap_or(0)) * SECOND;
    let day = of.day().unwrap_or(0).checked_mul(DAY);
    let millis = day.and_then(|day| day.checked_add(clock / PER_MILLI - offset));
    let millis = millis.ok_or_else(|| thrown("ArithmeticException", "long overflow"))?;
    let zone = match of.zone() {
        Some(Named::Named(name)) => Zone::parse(&name).ok_or_else(null)?,
        _ => Zone::Fixed(offset),
    };
    let nanos = u32::try_from(clock % PER_MILLI).unwrap_or(0);
    Ok(pattern.write(Moment { millis, nanos }, &zone))
}

/// How Java says that a text was not read.
fn unread(text: &str, why: Unread) -> Fault {
    let place = |at: usize| {
        text.get(..at)
            .map_or(at, |read| read.encode_utf16().count())
    };
    let why = match why {
        Unread::At(at) => format!(" at index {}", place(at)),
        Unread::More(at) => format!(", unparsed text found at index {}", place(at)),
        Unread::Unfit => ": its parts make no date".to_owned(),
    };
    let why = format!("Text '{text}' could not be parsed{why}");
    thrown("DateTimeParseException", why)
}

fn read(given: &str, parts: Parts) -> Result<Time, Fault> {
    let local = Local {
        day: parts.local.div_euclid(DAY),
        nanos: parts.local.rem_euclid(DAY) * PER_MILLI + i64::from(parts.nanos),
    };
    let offset = i32::try_from(parts.offset / SECOND).unwrap_or(0);
    Ok(match (parts.has.date, parts.has.clock) {
        (true, true) if let Some(zone) = parts.zone => {
            Time::Zoned(local, offset, Named::Named(zone.into()))
        }
        (true, true) if parts.has.offset => Time::Offset(local, offset),
        (true, true) => Time::Local(local),
        (true, false) => Time::Date(local.day),
        (false, true) => Time::Clock(local.nanos),
        (false, false) => {
            let why = format!("Text '{given}' has neither a whole date nor a time of day");
            return Err(thrown("DateTimeException", why));
        }
    })
}
