//! Writing a date with a pattern.

use std::fmt::Write;

use super::{
    Item, Locale, Number, Pattern, Sign, offset,
    resolve::{JULIAN_EPOCH, first_week, week_of_month, week_year},
};
use crate::{
    aggs::zone::Zone,
    date_format::{civil_from_days, days_from_civil},
    moment::Moment,
};

const MILLIS_PER_DAY: i64 = 86_400_000;
const NOON: i64 = MILLIS_PER_DAY / 2;

/// The parts of a local time.
struct Local<'z> {
    /// Since 1970-01-01.
    days: i64,
    year: i64,
    month: i64,
    day: i64,
    day_of_year: i64,
    /// From Monday, 0.
    weekday: i64,
    /// From the day that the locale's weeks start with, 1.
    day_of_week: i64,
    week_year: i64,
    week: i64,
    week_of_month: i64,
    of_day: i64,
    /// Past the millisecond.
    nanos: u32,
    offset: i64,
    zone: &'z Zone,
}

impl Pattern {
    /// `millis` written as local time in `zone`.
    #[must_use]
    pub fn format(&self, millis: i64, zone: &Zone) -> String {
        self.write(Moment::at(millis), zone)
    }

    /// `moment` written as local time in `zone`.
    pub(crate) fn write(&self, moment: Moment, zone: &Zone) -> String {
        let offset = zone.offset_at(moment.millis);
        let local = moment.millis + offset;
        let days = local.div_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        // 1970-01-01 was a Thursday.
        let weekday = (days + 3).rem_euclid(7);
        let weeks = self.locale.week;
        // Milliseconds are too few for a year that Java does not have.
        let week_year = week_year(days, year, weeks).unwrap_or(year);
        let first_week = first_week(week_year, weeks).unwrap_or(days);
        let parts = Local {
            days,
            year,
            month: month.into(),
            day: day.into(),
            day_of_year: days - days_from_civil(year, 1, 1) + 1,
            weekday,
            day_of_week: (weekday - weeks.starts).rem_euclid(7) + 1,
            week_year,
            week: (days - first_week) / 7 + 1,
            week_of_month: week_of_month(days, weeks),
            of_day: local.rem_euclid(MILLIS_PER_DAY),
            nanos: moment.nanos,
            offset,
            zone,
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
        .map(|pattern| pattern.write(moment, &Zone::UTC))
        .unwrap_or_default()
}

fn write_items(out: &mut String, items: &[Item], parts: &Local, locale: Locale) {
    for item in items {
        match item {
            Item::Text(text) => out.push_str(text),
            Item::Optional(section) => write_items(out, section, parts, locale),
            Item::AnyCase => {}
            Item::Number(number) => write_number(out, *number, parts),
            Item::ShortYear(field) => {
                let _ = write!(out, "{:02}", parts.number(*field).abs() % 100);
            }
            Item::Fraction { least, most } => {
                let fraction = format!("{:03}{:06}", parts.of_day % 1000, parts.nanos);
                let digits = fraction.trim_end_matches('0').len();
                out.push_str(&fraction[..digits.clamp(*least, *most)]);
            }
            Item::Name(letter, width) => {
                let at = match letter {
                    'G' => i64::from(parts.year > 0),
                    'Q' | 'q' => parts.quarter() - 1,
                    'M' | 'L' => parts.month - 1,
                    _ => parts.weekday,
                };
                out.push_str(name(locale, *letter, *width, at));
            }
            Item::Half => out.push_str(name(locale, 'a', 1, parts.of_day / NOON)),
            Item::Offset(letter, width) => offset::write(out, *letter, *width, parts.offset),
            Item::Zone(_) => offset::write(out, 'X', 3, parts.offset),
            Item::ZoneId | Item::ZoneName => match parts.zone {
                Zone::Named(zone) if *item == Item::ZoneId => {
                    out.push_str(zone.iana_name().unwrap_or("UTC"));
                }
                // Java has a name such as `EST` for some.
                Zone::Named(_) => offset::write(out, 'O', 4, parts.offset),
                Zone::Fixed(_) => offset::write(out, 'X', 5, parts.offset),
            },
            Item::Padded(width, item) => {
                let mut padded = String::new();
                write_items(&mut padded, std::slice::from_ref(item), parts, locale);
                let _ = write!(out, "{padded:>width$}");
            }
        }
    }
}

fn name(locale: Locale, letter: char, width: usize, at: i64) -> &'static str {
    let names = locale.names(letter, width);
    let at = usize::try_from(at).ok();
    at.and_then(|at| names.get(at)).copied().unwrap_or_default()
}

impl Local<'_> {
    fn quarter(&self) -> i64 {
        (self.month + 2) / 3
    }

    /// What the numbers of the letter `field` count.
    fn number(&self, field: char) -> i64 {
        let hour = self.of_day / 3_600_000;
        match field {
            'Q' => self.quarter(),
            'M' => self.month,
            'd' => self.day,
            'D' => self.day_of_year,
            'F' => (self.day - 1) / 7 + 1,
            'W' => self.week_of_month,
            'x' => self.week_year,
            'w' => self.week,
            'e' => self.day_of_week,
            'g' => self.days + JULIAN_EPOCH,
            'H' => hour,
            'k' => (hour + 23) % 24 + 1,
            'h' => (hour + 11) % 12 + 1,
            'K' => hour % 12,
            'm' => self.of_day / 60_000 % 60,
            's' => self.of_day / 1000 % 60,
            'n' => self.of_day % 1000 * 1_000_000 + i64::from(self.nanos),
            'A' => self.of_day,
            'N' => self.of_day * 1_000_000 + i64::from(self.nanos),
            // The year of an era counts back before year 1.
            'y' if self.year < 1 => 1 - self.year,
            _ => self.year,
        }
    }
}

fn write_number(out: &mut String, number: Number, parts: &Local) {
    let value = parts.number(number.field);
    let digits = value.abs().to_string();
    if value < 0 {
        out.push('-');
    } else if number.sign == Sign::PastLeast && digits.len() > number.least {
        out.push('+');
    }
    let _ = write!(out, "{digits:0>width$}", width = number.least);
}
