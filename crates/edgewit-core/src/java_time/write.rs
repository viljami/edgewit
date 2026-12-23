//! Writing a date with a pattern.

use std::fmt::Write;

use super::{DAYS, Item, MONTHS, Names, Pattern, name};
use crate::date_format::{civil_from_days, days_from_civil};

const MILLIS_PER_DAY: i64 = 86_400_000;

/// The parts of a local time.
struct Local {
    year: i64,
    month: u32,
    day: u32,
    day_of_year: i64,
    weekday: usize,
    of_day: i64,
    offset: i64,
}

impl Pattern {
    /// `millis` written as local time `offset` milliseconds from UTC.
    #[must_use]
    pub fn format(&self, millis: i64, offset: i64) -> String {
        let local = millis + offset;
        let days = local.div_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let parts = Local {
            year,
            month,
            day,
            day_of_year: days - days_from_civil(year, 1, 1) + 1,
            // 1970-01-01 was a Thursday.
            weekday: usize::try_from((days + 3).rem_euclid(7)).unwrap_or(0),
            of_day: local.rem_euclid(MILLIS_PER_DAY),
            offset,
        };
        let mut out = String::new();
        write_items(&mut out, &self.items, &parts, self.names);
        out
    }
}

fn write_items(out: &mut String, items: &[Item], parts: &Local, names: Names) {
    for item in items {
        match item {
            Item::Text(text) => out.push_str(text),
            Item::Optional(section) => write_items(out, section, parts, names),
            Item::Field(letter, width) => write_field(out, *letter, *width, parts, names),
        }
    }
}

fn write_field(out: &mut String, letter: char, width: usize, parts: &Local, names: Names) {
    let hour = parts.of_day / 3_600_000;
    let number = match (letter, width) {
        ('y' | 'u', 2) => parts.year.rem_euclid(100),
        ('y' | 'u', _) => parts.year,
        ('M', 3..) => {
            out.push_str(name(MONTHS[parts.month as usize - 1], width, names));
            return;
        }
        ('M', _) => i64::from(parts.month),
        ('d', _) => i64::from(parts.day),
        ('D', _) => parts.day_of_year,
        ('H', _) => hour,
        ('h', _) => (hour + 11) % 12 + 1,
        ('a', _) => {
            out.push_str(if hour < 12 { "AM" } else { "PM" });
            return;
        }
        ('m', _) => parts.of_day / 60_000 % 60,
        ('s', _) => parts.of_day / 1000 % 60,
        ('S', _) => {
            let fraction = format!("{:03}000000", parts.of_day % 1000);
            out.push_str(&fraction[..width]);
            return;
        }
        ('E', _) => {
            out.push_str(name(DAYS[parts.weekday], width, names));
            return;
        }
        _ => {
            write_offset(out, letter, width, parts.offset);
            return;
        }
    };
    let is_year = matches!(letter, 'y' | 'u') && width >= 4;
    if is_year && number > 0 && number.to_string().len() > width {
        // A year past 9999 has a sign.
        out.push('+');
    }
    let _ = write!(out, "{number:0width$}");
}

/// `offset` as `Z` (`+0200`, or `Z` or `+02:00` for `ZZZZZ`), `X` (`Z` for zero, `+02` or `+0230`; `XX` `+0200`,
/// `XXX` `+02:00`) or `x` (as `X`, zero as `+00`) write it.
fn write_offset(out: &mut String, letter: char, width: usize, offset: i64) {
    if offset == 0 && matches!((letter, width), ('X', _) | ('Z', 5)) {
        out.push('Z');
        return;
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.abs() / 60_000;
    let (hours, minutes) = (minutes / 60, minutes % 60);
    let _ = match (letter, width) {
        ('X' | 'x', 1) if minutes == 0 => write!(out, "{sign}{hours:02}"),
        ('Z', 1..=3) | ('X' | 'x', 1 | 2) => write!(out, "{sign}{hours:02}{minutes:02}"),
        _ => write!(out, "{sign}{hours:02}:{minutes:02}"),
    };
}
