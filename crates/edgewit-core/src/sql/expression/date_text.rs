//! `DATE_FORMAT`, `TIME_FORMAT`, `STR_TO_DATE` and `GET_FORMAT`: dates as text by a pattern of `%` specifiers. Letters
//! outside them are a Java date pattern's, as the plugin reads them: `yyyy-MM` works too.

use std::fmt::Write as _;

use jiff::civil::{Date, DateTime, Time};

use super::weeks;

/// `at` by `pattern`.
pub fn format(at: DateTime, pattern: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        let (plain, tail) = rest.split_once('%').unwrap_or((rest, ""));
        written(&mut out, at, plain);
        let Some(letter) = tail.chars().next() else {
            if rest.ends_with('%') {
                out.push('%');
            }
            break;
        };
        match (date_part(at.date(), letter), time_part(at.time(), letter)) {
            (Some(text), _) | (_, Some(text)) => out.push_str(&text),
            _ => out.push(letter),
        }
        rest = &tail[letter.len_utf8()..];
    }
    out
}

/// A time of day by `pattern`: the year, the month and the day are 0, and what a time does not have, such as a
/// weekday, makes it `NULL`.
pub fn format_time(at: Time, pattern: &str) -> Option<String> {
    let mut out = String::new();
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        if letter != '%' {
            out.push(letter);
            continue;
        }
        let letter = letters.next()?;
        match time_part(at, letter) {
            Some(text) => out.push_str(&text),
            None => match letter {
                'Y' => out.push_str("0000"),
                'y' | 'm' | 'd' => out.push_str("00"),
                'c' | 'e' => out.push('0'),
                'a' | 'b' | 'D' | 'j' | 'M' | 'U' | 'u' | 'V' | 'v' | 'W' | 'w' | 'X' | 'x' => {
                    return None;
                }
                other => out.push(other),
            },
        }
    }
    Some(out)
}

/// Text between the specifiers: runs of a Java date pattern's letters as their part of the date, the rest as it is.
fn written(out: &mut String, at: DateTime, plain: &str) {
    let mut rest = plain;
    while let Some(first) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(first).len();
        let part = match (first, run) {
            ('y' | 'u', 4) => Some(format!("{:04}", at.year())),
            ('y' | 'u', 2) => Some(format!("{:02}", at.year() % 100)),
            ('M', 2) => Some(format!("{:02}", at.month())),
            ('M', 3) => Some(weeks::month_name(at.date())[..3].to_owned()),
            ('M', 4) => Some(weeks::month_name(at.date()).to_owned()),
            ('d', 2) => Some(format!("{:02}", at.day())),
            ('H', 2) => Some(format!("{:02}", at.hour())),
            ('m', 2) => Some(format!("{:02}", at.minute())),
            ('s', 2) => Some(format!("{:02}", at.second())),
            ('S', 3) => Some(format!("{:03}", at.millisecond())),
            _ => None,
        };
        match part {
            Some(part) => out.push_str(&part),
            None => out.push_str(&rest[..run]),
        }
        rest = &rest[run..];
    }
}

/// What the specifier `letter` shows of a date.
fn date_part(date: Date, letter: char) -> Option<String> {
    let (month, day) = (date.month(), date.day());
    let week = |mode: i64| weeks::week(date, mode).unwrap_or_default().to_string();
    let year = |mode: i64| weeks::year(date, mode).unwrap_or_default().to_string();
    Some(match letter {
        'a' => weeks::day_name(date)[..3].to_owned(),
        'b' => weeks::month_name(date)[..3].to_owned(),
        'c' | 'm' => format!("{month:02}"),
        'D' => {
            let ending = match day {
                1 | 21 | 31 => "st",
                2 | 22 => "nd",
                3 | 23 => "rd",
                _ => "th",
            };
            format!("{day}{ending}")
        }
        'd' => format!("{day:02}"),
        'e' => day.to_string(),
        'j' => format!("{:03}", date.day_of_year()),
        'M' => weeks::month_name(date).to_owned(),
        'U' => week(0),
        'u' => week(1),
        'V' => week(2),
        'v' => week(3),
        'W' => weeks::day_name(date).to_owned(),
        'w' => date.weekday().to_monday_one_offset().to_string(),
        'X' => year(2),
        'x' => year(3),
        'Y' => format!("{:04}", date.year()),
        'y' => format!("{:02}", date.year().rem_euclid(100)),
        _ => return None,
    })
}

/// What the specifier `letter` shows of a time of day.
fn time_part(time: Time, letter: char) -> Option<String> {
    let (hour, minute, second) = (time.hour(), time.minute(), time.second());
    let twelve = if hour % 12 == 0 { 12 } else { hour % 12 };
    let half = if hour < 12 { "AM" } else { "PM" };
    Some(match letter {
        'f' => format!("{:06}", time.subsec_nanosecond() / 1000),
        'H' => format!("{hour:02}"),
        'h' | 'I' => format!("{twelve:02}"),
        'i' => format!("{minute:02}"),
        'k' => hour.to_string(),
        'l' => twelve.to_string(),
        'p' => half.to_owned(),
        'r' => format!("{twelve:02}:{minute:02}:{second:02} {half}"),
        'S' | 's' => format!("{second:02}"),
        'T' => format!("{hour:02}:{minute:02}:{second:02}"),
        _ => return None,
    })
}

/// What `STR_TO_DATE` has read so far.
#[derive(Default)]
struct Read {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    hour: i64,
    minute: i64,
    second: i64,
    /// Whether an hour of twelve is one of the afternoon.
    afternoon: Option<bool>,
}

/// The date and time `text` writes by `pattern`: `None` when it does not, or without a year, a month and a day.
/// Text after the pattern's end is let be.
pub fn parse(text: &str, pattern: &str) -> Option<DateTime> {
    let mut read = Read::default();
    let mut rest = text;
    let mut letters = expanded(pattern).chars().collect::<Vec<_>>().into_iter();
    while let Some(letter) = letters.next() {
        if letter == '%' {
            let specifier = letters.next()?;
            rest = specified(&mut read, rest, specifier)?;
        } else {
            rest = rest.strip_prefix(letter)?;
        }
    }
    let hour = match read.afternoon {
        Some(afternoon) => read.hour % 12 + if afternoon { 12 } else { 0 },
        None => read.hour,
    };
    let small = |number: i64| i8::try_from(number).ok();
    let date = Date::new(
        i16::try_from(read.year?).ok()?,
        small(read.month?)?,
        small(read.day?)?,
    );
    let time = Time::new(small(hour)?, small(read.minute)?, small(read.second)?, 0);
    Some(date.ok()?.to_datetime(time.ok()?))
}

/// `pattern` with `%r` and `%T` as the specifiers they stand for.
fn expanded(pattern: &str) -> String {
    pattern
        .replace("%T", "%H:%i:%s")
        .replace("%r", "%h:%i:%s %p")
}

/// Reads what `specifier` stands for from the start of `text`; the rest of it.
fn specified<'a>(read: &mut Read, text: &'a str, specifier: char) -> Option<&'a str> {
    let number = |most: usize| {
        let digits = text
            .bytes()
            .take(most)
            .take_while(u8::is_ascii_digit)
            .count();
        Some((text[..digits].parse::<i64>().ok()?, &text[digits..]))
    };
    let named = |short: bool| {
        let (month, length) = weeks::month_named(text, short)?;
        Some((i64::from(month), &text[length..]))
    };
    let (place, (value, rest)) = match specifier {
        'Y' => (&mut read.year, number(4)?),
        'y' => {
            let (year, rest) = number(2)?;
            (&mut read.year, (year + 2000, rest))
        }
        'c' | 'm' => (&mut read.month, number(2)?),
        'b' => (&mut read.month, named(true)?),
        'M' => (&mut read.month, named(false)?),
        'd' | 'e' => (&mut read.day, number(2)?),
        other => return clocked(read, text, other, number),
    };
    *place = Some(value);
    Some(rest)
}

/// [`specified`] for the parts of a time, and for those that say nothing a date needs.
fn clocked<'a>(
    read: &mut Read,
    text: &'a str,
    specifier: char,
    number: impl Fn(usize) -> Option<(i64, &'a str)>,
) -> Option<&'a str> {
    let place = match specifier {
        'H' | 'k' | 'h' | 'I' | 'l' => &mut read.hour,
        'i' => &mut read.minute,
        'S' | 's' => &mut read.second,
        'f' => return number(6).map(|(_, rest)| rest),
        'j' => return number(3).map(|(_, rest)| rest),
        'a' | 'W' => return Some(text.trim_start_matches(char::is_alphabetic)),
        'p' => {
            let (half, rest) = text.split_at_checked(2)?;
            read.afternoon = Some(match half.to_ascii_uppercase().as_str() {
                "AM" => false,
                "PM" => true,
                _ => return None,
            });
            return Some(rest);
        }
        other => return text.strip_prefix(other),
    };
    let (value, rest) = number(2)?;
    *place = value;
    Some(rest)
}

/// `GET_FORMAT(kind, name)`: the pattern of a date, a time or a timestamp in the way `name` names.
pub fn known(kind: &str, name: &str) -> Option<String> {
    let (date, time) = match name.to_ascii_uppercase().as_str() {
        "USA" => ("%m.%d.%Y", "%h:%i:%s %p"),
        "JIS" | "ISO" => ("%Y-%m-%d", "%H:%i:%s"),
        "EUR" => ("%d.%m.%Y", "%H.%i.%s"),
        "INTERNAL" => ("%Y%m%d", "%H%i%s"),
        _ => return None,
    };
    let stamp = match name.to_ascii_uppercase().as_str() {
        "USA" | "EUR" => "%Y-%m-%d %H.%i.%s",
        "INTERNAL" => "%Y%m%d%H%i%s",
        _ => "%Y-%m-%d %H:%i:%s",
    };
    let mut pattern = String::new();
    let _ = match kind.to_ascii_uppercase().as_str() {
        "DATE" => pattern.write_str(date),
        "TIME" => pattern.write_str(time),
        "TIMESTAMP" | "DATETIME" => pattern.write_str(stamp),
        _ => return None,
    };
    Some(pattern)
}

#[cfg(test)]
mod tests;
