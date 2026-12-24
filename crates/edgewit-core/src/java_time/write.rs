//! Writing a date with a pattern.

use std::fmt::Write;

use super::{
    Item, Locale, Number, Pattern, Sign,
    resolve::{first_week, week_year},
};
use crate::{
    date_format::{civil_from_days, days_from_civil},
    moment::Moment,
};

const MILLIS_PER_DAY: i64 = 86_400_000;
const NOON: i64 = MILLIS_PER_DAY / 2;

/// The parts of a local time.
struct Local {
    year: i64,
    month: u32,
    day: u32,
    day_of_year: i64,
    /// From Monday, 0.
    weekday: i64,
    /// From the day that the locale's weeks start with, 1.
    day_of_week: i64,
    week_year: i64,
    week: i64,
    of_day: i64,
    /// Past the millisecond.
    nanos: u32,
    offset: i64,
}

impl Pattern {
    /// `millis` written as local time `offset` milliseconds from UTC.
    #[must_use]
    pub fn format(&self, millis: i64, offset: i64) -> String {
        self.write(Moment::at(millis), offset)
    }

    /// `moment` written as local time `offset` milliseconds from UTC.
    pub(crate) fn write(&self, moment: Moment, offset: i64) -> String {
        let local = moment.millis + offset;
        let days = local.div_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        // 1970-01-01 was a Thursday.
        let weekday = (days + 3).rem_euclid(7);
        let weeks = self.locale.week;
        let week_year = week_year(days, year, weeks);
        let parts = Local {
            year,
            month,
            day,
            day_of_year: days - days_from_civil(year, 1, 1) + 1,
            weekday,
            day_of_week: (weekday - weeks.starts).rem_euclid(7) + 1,
            week_year,
            week: (days - first_week(week_year, weeks)) / 7 + 1,
            of_day: local.rem_euclid(MILLIS_PER_DAY),
            nanos: moment.nanos,
            offset,
        };
        let mut out = String::new();
        write_items(&mut out, &self.items, &parts, self.locale);
        out
    }
}

/// `moment` as Java's `Instant` shows it: seconds always, and a fraction of three, six or nine digits if there is one.
pub(crate) fn iso(moment: Moment) -> String {
    let fraction = match (moment.millis.rem_euclid(1000), moment.nanos) {
        (0, 0) => "",
        (_, 0) => ".SSS",
        (_, nanos) if nanos % 1000 == 0 => ".SSSSSS",
        _ => ".SSSSSSSSS",
    };
    Pattern::compile(&format!("yyyy-MM-dd'T'HH:mm:ss{fraction}'Z'"), Locale::ROOT)
        .map(|pattern| pattern.write(moment, 0))
        .unwrap_or_default()
}

fn write_items(out: &mut String, items: &[Item], parts: &Local, locale: Locale) {
    for item in items {
        match item {
            Item::Text(text) => out.push_str(text),
            Item::Optional(section) => write_items(out, section, parts, locale),
            Item::AnyCase => {}
            Item::Number(number) => write_number(out, *number, parts),
            Item::ShortYear => {
                let _ = write!(out, "{:02}", parts.year.rem_euclid(100));
            }
            Item::Fraction { least, most } => {
                let fraction = format!("{:03}{:06}", parts.of_day % 1000, parts.nanos);
                let digits = fraction.trim_end_matches('0').len();
                out.push_str(&fraction[..digits.clamp(*least, *most)]);
            }
            Item::Name('M', width) => {
                out.push_str(locale.months(*width)[parts.month as usize - 1]);
            }
            Item::Name(_, width) => {
                let day = usize::try_from(parts.weekday).unwrap_or(0);
                out.push_str(locale.days(*width)[day]);
            }
            Item::Half => out.push_str(locale.halves()[usize::from(parts.of_day >= NOON)]),
            Item::Offset(letter, width) => write_offset(out, *letter, *width, parts.offset),
            Item::Zone(_) => write_offset(out, 'X', 3, parts.offset),
        }
    }
}

fn write_number(out: &mut String, number: Number, parts: &Local) {
    let hour = parts.of_day / 3_600_000;
    let value = match number.field {
        'M' => i64::from(parts.month),
        'd' => i64::from(parts.day),
        'D' => parts.day_of_year,
        'x' => parts.week_year,
        'w' => parts.week,
        'e' => parts.day_of_week,
        'H' => hour,
        'h' => (hour + 11) % 12 + 1,
        'm' => parts.of_day / 60_000 % 60,
        's' => parts.of_day / 1000 % 60,
        _ => parts.year,
    };
    let digits = value.abs().to_string();
    if value < 0 {
        out.push('-');
    } else if number.sign == Sign::PastLeast && digits.len() > number.least {
        out.push('+');
    }
    let _ = write!(out, "{digits:0>width$}", width = number.least);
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
