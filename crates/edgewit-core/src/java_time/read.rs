//! Reading text with a pattern.

use super::{DAYS, Item, MONTHS, Names, Parsed, Pattern, name};
use crate::date_format::{Unit, civil_from_days, days_from_civil};

const MILLIS_PER_DAY: i64 = 86_400_000;

/// The most digits a number of any width reads, so that it fits an `i64`.
const MOST_DIGITS: usize = 18;

/// The fields a text gave.
#[derive(Debug, Clone, Default)]
struct Fields {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    day_of_year: Option<i64>,
    hour: Option<i64>,
    hour_of_half: Option<i64>,
    pm: Option<bool>,
    minute: Option<i64>,
    second: Option<i64>,
    nanos: Option<i64>,
    offset: Option<i64>,
}

impl Pattern {
    /// `text` read with the pattern, `None` when it does not match.
    #[must_use]
    pub fn parse(&self, text: &str) -> Option<Parsed> {
        self.read(text).map(|(parsed, _)| parsed)
    }

    /// `text` read with the pattern, and the smallest unit it gave.
    pub(crate) fn read(&self, text: &str) -> Option<(Parsed, Unit)> {
        let mut fields = Fields::default();
        let rest = sequence(&self.items, text, &mut fields, self.names)?;
        if !rest.is_empty() {
            return None;
        }
        fields.resolve()
    }
}

/// Reads `items` from the start of `text`; the text left.
fn sequence<'t>(
    items: &[Item],
    mut text: &'t str,
    fields: &mut Fields,
    names: Names,
) -> Option<&'t str> {
    for (at, item) in items.iter().enumerate() {
        text = match item {
            Item::Text(literal) => text.strip_prefix(literal.as_str())?,
            Item::Optional(section) => {
                let mut tried = fields.clone();
                match sequence(section, text, &mut tried, names) {
                    Some(rest) => {
                        *fields = tried;
                        rest
                    }
                    None => text,
                }
            }
            Item::Field(letter, width) => {
                let reserved = reserved(&items[at + 1..]);
                one(*letter, *width, text, reserved, fields, names)?
            }
        };
    }
    Some(text)
}

/// The digits that the fixed-width numbers right after a number take, so that the number leaves them.
fn reserved(after: &[Item]) -> usize {
    after
        .iter()
        .map_while(|item| match item {
            Item::Field(letter, width) => fixed(*letter, *width),
            _ => None,
        })
        .sum()
}

/// The width of a number that has a fixed one.
fn fixed(letter: char, width: usize) -> Option<usize> {
    match (letter, width) {
        ('y' | 'u' | 'M' | 'd' | 'H' | 'h' | 'm' | 's', 2) => Some(2),
        ('y' | 'u', 4..) | ('D', 3) | ('S', _) => Some(width),
        _ => None,
    }
}

/// Reads one field from the start of `text`; the text left.
fn one<'t>(
    letter: char,
    width: usize,
    text: &'t str,
    reserved: usize,
    fields: &mut Fields,
    names: Names,
) -> Option<&'t str> {
    match (letter, width) {
        ('M', 3..) => {
            let (at, rest) = named(text, &MONTHS, width, names)?;
            fields.month = Some(i64::try_from(at).ok()? + 1);
            Some(rest)
        }
        ('E', _) => named(text, &DAYS, width, names).map(|(_, rest)| rest),
        ('a', _) => {
            let half = text.get(..2)?;
            let pm = match (half, names) {
                ("AM", _) => false,
                ("PM", _) => true,
                (half, Names::English) if half.eq_ignore_ascii_case("am") => false,
                (half, Names::English) if half.eq_ignore_ascii_case("pm") => true,
                _ => return None,
            };
            fields.pm = Some(pm);
            Some(&text[2..])
        }
        ('Z' | 'X' | 'x', _) => {
            let (offset, rest) = offset(letter, width, text)?;
            fields.offset = Some(offset);
            Some(rest)
        }
        ('S', _) => {
            let (digits, rest) = digits(text, width, width)?;
            fields.nanos = format!("{digits:0<9}").parse().ok();
            Some(rest)
        }
        _ => {
            let (least, most) = match fixed(letter, width) {
                Some(width) => (width, width),
                None if letter == 'D' => (width, 3),
                None => (width, MOST_DIGITS),
            };
            let run = text.bytes().take_while(u8::is_ascii_digit).count();
            let most = most.min(run.saturating_sub(reserved)).max(least.min(run));
            let (digits, rest) = digits(text, least, most)?;
            let value: i64 = digits.parse().ok()?;
            let slot = match letter {
                'y' | 'u' if width == 2 => {
                    fields.year = Some(2000 + value);
                    return Some(rest);
                }
                'y' | 'u' => &mut fields.year,
                'M' => &mut fields.month,
                'd' => &mut fields.day,
                'D' => &mut fields.day_of_year,
                'H' => &mut fields.hour,
                'h' => &mut fields.hour_of_half,
                'm' => &mut fields.minute,
                's' => &mut fields.second,
                _ => return None,
            };
            *slot = Some(value);
            Some(rest)
        }
    }
}

/// From `least` to `most` ASCII digits at the start of `text`, as many as there are, and the text after them.
fn digits(text: &str, least: usize, most: usize) -> Option<(&str, &str)> {
    let len = text
        .bytes()
        .take(most)
        .take_while(u8::is_ascii_digit)
        .count();
    (len >= least && len > 0).then(|| text.split_at(len))
}

/// The position of the name in `names` that `text` starts with, and the text after it.
fn named<'t>(
    text: &'t str,
    full_names: &[&str],
    width: usize,
    names: Names,
) -> Option<(usize, &'t str)> {
    full_names.iter().enumerate().find_map(|(at, full)| {
        let wanted = name(full, width, names);
        let start = text.get(..wanted.len())?;
        let matches = match names {
            Names::Root => start == wanted,
            Names::English => start.eq_ignore_ascii_case(wanted),
        };
        matches.then(|| (at, &text[wanted.len()..]))
    })
}

/// An offset at the start of `text` in milliseconds, and the text after it. `Z`: `+HHMM` (`ZZZZZ`: `+HH:MM` or `Z`);
/// `X`: `Z`, `+HH` or `+HHMM` (`XX`: `+HHMM`, `XXX`: `+HH:MM`); `x` as `X` without `Z`.
fn offset(letter: char, width: usize, text: &str) -> Option<(i64, &str)> {
    let zulu = matches!((letter, width), ('X', _) | ('Z', 5));
    if zulu && let Some(rest) = text.strip_prefix('Z') {
        return Some((0, rest));
    }
    let sign = match text.bytes().next()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, rest) = digits(&text[1..], 2, 2)?;
    let (minutes, rest) = match (letter, width) {
        ('Z', 1..=3) | ('X' | 'x', 2) => digits(rest, 2, 2)?,
        ('X' | 'x', 1) => digits(rest, 2, 2).unwrap_or(("0", rest)),
        _ => digits(rest.strip_prefix(':')?, 2, 2)?,
    };
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    (hours <= 18 && minutes <= 59).then_some((sign * (hours * 60 + minutes) * 60_000, rest))
}

impl Fields {
    /// The date the fields give, and its smallest unit. A missing year is 1970, a missing month or day the first;
    /// `h` without `a` gives no time of day, as OpenSearch reads it.
    fn resolve(self) -> Option<(Parsed, Unit)> {
        let year = self.year.unwrap_or(1970);
        let (month, day) = match (self.month, self.day, self.day_of_year) {
            (None, None, Some(of_year)) => {
                let first = days_from_civil(year, 1, 1);
                let (found, month, day) = civil_from_days(first + of_year - 1);
                if of_year < 1 || found != year {
                    return None;
                }
                (month, day)
            }
            (month, day, _) => (
                u32::try_from(month.unwrap_or(1)).ok()?,
                u32::try_from(day.unwrap_or(1)).ok()?,
            ),
        };
        if !(1..=12).contains(&month)
            || civil_from_days(days_from_civil(year, month, day)) != (year, month, day)
        {
            return None;
        }
        let hour = match (self.hour, self.hour_of_half, self.pm) {
            (Some(hour), _, _) => Some(hour),
            (None, Some(hour), Some(pm)) if (1..=12).contains(&hour) => {
                Some(hour % 12 + if pm { 12 } else { 0 })
            }
            (None, Some(hour), None) if (1..=12).contains(&hour) => None,
            (None, Some(_), _) => return None,
            (None, None, _) => None,
        };
        let timed = hour.is_some();
        let (minute, second, nanos) = if timed || self.hour_of_half.is_none() {
            (self.minute, self.second, self.nanos)
        } else {
            (None, None, None)
        };
        if hour > Some(23) || minute > Some(59) || second > Some(59) {
            return None;
        }
        let unit = [
            (nanos.is_some(), Unit::Milli),
            (second.is_some(), Unit::Second),
            (minute.is_some(), Unit::Minute),
            (hour.is_some(), Unit::Hour),
            (self.day.is_some() || self.day_of_year.is_some(), Unit::Day),
            (self.month.is_some(), Unit::Month),
        ]
        .into_iter()
        .find_map(|(given, unit)| given.then_some(unit))
        .unwrap_or(if self.hour_of_half.is_some() {
            Unit::Day
        } else {
            Unit::Year
        });
        let local = days_from_civil(year, month, day) * MILLIS_PER_DAY
            + ((hour.unwrap_or(0) * 60 + minute.unwrap_or(0)) * 60 + second.unwrap_or(0)) * 1000
            + nanos.unwrap_or(0) / 1_000_000;
        let parsed = match self.offset {
            Some(offset) => Parsed::Offset(local - offset, offset),
            None => Parsed::Local(local),
        };
        Some((parsed, unit))
    }
}
