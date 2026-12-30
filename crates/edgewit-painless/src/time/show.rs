//! How Java writes dates and times.

use std::fmt::Write;

use super::{Local, SECOND, Seconds, Time, Zone, civil::Civil};

/// The names of the weekdays.
pub const DAYS: [&str; 7] = [
    "MONDAY",
    "TUESDAY",
    "WEDNESDAY",
    "THURSDAY",
    "FRIDAY",
    "SATURDAY",
    "SUNDAY",
];

/// How a time of day is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Digits {
    /// Seconds only if there are any, and 3, 6 or 9 digits after the point.
    Short,
    /// Seconds always.
    Seconds,
    /// At least 3 digits after the point, as OpenSearch writes dates.
    Fraction,
}

/// `toString()`
#[must_use]
pub fn text(of: &Time) -> String {
    match of {
        Time::Date(day) => date(*day),
        Time::Clock(nanos) => clock(*nanos, Digits::Short),
        Time::Local(local) => both(*local, Digits::Short),
        Time::Offset(local, seconds) => both(*local, Digits::Short) + &offset(*seconds),
        Time::Zoned(local, seconds, zone) => {
            let text = both(*local, Digits::Short) + &offset(*seconds);
            match zone {
                Zone::Fixed(_) => text,
                Zone::Named(name) => format!("{text}[{name}]"),
            }
        }
        Time::Instant(at) => both(Local::of(at.seconds, at.nanos), Digits::Seconds) + "Z",
        Time::Duration(length) => duration(*length),
        Time::Period(parts) => period(*parts),
        Time::Zone(Zone::Fixed(seconds)) => offset(*seconds),
        Time::Zone(Zone::Named(name)) => name.to_string(),
        Time::Unit(unit) => unit.shown().to_owned(),
        Time::Field(field) => field.shown().to_owned(),
        Time::Format(format) => match &format.form {
            super::Form::Pattern(pattern) => pattern.to_string(),
            super::Form::Named(name) => (*name).to_owned(),
        },
        Time::Locale(tag) => tag.replace('-', "_"),
        Time::Old(millis) => old(millis.get()),
        Time::Adjuster(_) => of.class().to_owned(),
        Time::Weekday(_) | Time::Month(_) | Time::Style(_) => {
            let name = of.named().map(|(name, _)| name);
            name.unwrap_or_default().to_owned()
        }
    }
}

/// How OpenSearch writes it in an answer, if it can.
#[must_use]
pub fn json(of: &Time) -> Option<String> {
    Some(match of {
        Time::Clock(nanos) => {
            let millis = nanos / 1_000_000 * 1_000_000;
            clock(millis, Digits::Fraction)
        }
        Time::Local(local) => both(*local, Digits::Fraction),
        Time::Offset(local, seconds) | Time::Zoned(local, seconds, _) => {
            both(*local, Digits::Fraction) + &offset(*seconds)
        }
        Time::Instant(at) => both(Local::of(at.seconds, at.nanos), Digits::Fraction) + "Z",
        Time::Old(millis) => {
            let at = Seconds::of_millis(millis.get());
            both(Local::of(at.seconds, at.nanos), Digits::Fraction) + "Z"
        }
        Time::Zone(_) | Time::Format(_) | Time::Adjuster(_) | Time::Locale(_) => return None,
        _ => text(of),
    })
}

fn date(day: i64) -> String {
    let civil = Civil::of(day);
    let sign = match civil.year {
        ..0 => "-",
        10_000.. => "+",
        _ => "",
    };
    let year = civil.year.abs();
    format!("{sign}{year:04}-{:02}-{:02}", civil.month, civil.day)
}

fn both(local: Local, digits: Digits) -> String {
    format!("{}T{}", date(local.day), clock(local.nanos, digits))
}

fn clock(of: i64, digits: Digits) -> String {
    let (seconds, nanos) = (of / SECOND, of % SECOND);
    let mut text = format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60);
    if digits != Digits::Short || seconds % 60 > 0 || nanos > 0 {
        // Writing to a text does not fail.
        let _ = write!(text, ":{:02}", seconds % 60);
    }
    let _ = match nanos {
        _ if digits == Digits::Fraction => {
            let all = format!("{nanos:09}");
            let kept = all.trim_end_matches('0').len().max(3);
            write!(text, ".{}", &all[..kept])
        }
        0 => Ok(()),
        _ if nanos % 1_000_000 == 0 => write!(text, ".{:03}", nanos / 1_000_000),
        _ if nanos % 1000 == 0 => write!(text, ".{:06}", nanos / 1000),
        _ => write!(text, ".{nanos:09}"),
    };
    text
}

/// `Z`, `+02:00` or `-00:30:15`.
#[must_use]
pub fn offset(seconds: i32) -> String {
    if seconds == 0 {
        return "Z".to_owned();
    }
    let sign = if seconds < 0 { '-' } else { '+' };
    let all = seconds.abs();
    let mut text = format!("{sign}{:02}:{:02}", all / 3600, all / 60 % 60);
    if all % 60 > 0 {
        let _ = write!(text, ":{:02}", all % 60);
    }
    text
}

fn duration(of: Seconds) -> String {
    // The parts have the sign of the whole.
    let borrows = of.seconds < 0 && of.nanos > 0;
    let seconds = of.seconds + i64::from(borrows);
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    let mut text = "PT".to_owned();
    for (part, letter) in [(hours, 'H'), (minutes, 'M')] {
        if part != 0 {
            let _ = write!(text, "{part}{letter}");
        }
    }
    if rest == 0 && of.nanos == 0 && text.len() > 2 {
        return text;
    }
    if borrows && rest == 0 {
        text.push('-');
    }
    let _ = write!(text, "{rest}");
    if of.nanos > 0 {
        let nanos = if borrows { SECOND - of.nanos } else { of.nanos };
        let _ = write!(text, ".{}", format!("{nanos:09}").trim_end_matches('0'));
    }
    text.push('S');
    text
}

fn period(parts: [i32; 3]) -> String {
    let mut text = "P".to_owned();
    for (part, letter) in parts.into_iter().zip(['Y', 'M', 'D']) {
        if part != 0 {
            let _ = write!(text, "{part}{letter}");
        }
    }
    if text.len() == 1 {
        text.push_str("0D");
    }
    text
}

/// `Thu Feb 29 12:34:56 UTC 2024`
fn old(millis: i64) -> String {
    let at = Seconds::of_millis(millis);
    let local = Local::of(at.seconds, 0);
    let civil = Civil::of(local.day);
    let short = |name: &str| name[..1].to_owned() + &name[1..3].to_lowercase();
    let day = usize::try_from(super::civil::weekday(local.day) - 1).unwrap_or_default();
    format!(
        "{} {} {:02} {} UTC {:04}",
        short(DAYS[day]),
        short(super::civil::month_name(civil.month)),
        civil.day,
        clock(local.nanos, Digits::Seconds),
        civil.year
    )
}
