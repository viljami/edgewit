//! Reading text with a pattern.

use super::{
    DAYS, Item, MONTHS, Names, Number, Parsed, Pattern, Sign, ZoneForm, name, resolve::Fields,
};
use crate::{aggs::zone::Zone, date_format::Fill};

/// A date read from text, and the nanoseconds past its millisecond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Read {
    pub parsed: Parsed,
    pub nanos: u32,
}

impl Pattern {
    /// `text` read with the pattern, `None` when it does not match.
    #[must_use]
    pub fn parse(&self, text: &str) -> Option<Parsed> {
        self.read(text, Fill::Start).map(|read| read.parsed)
    }

    /// `text` read with the pattern, its missing parts filled as `fill` asks.
    pub(crate) fn read(&self, text: &str, fill: Fill) -> Option<Read> {
        let mut reader = Reader {
            names: self.names,
            any_case: false,
            fields: Fields::default(),
        };
        let rest = reader.sequence(&self.items, text)?;
        if !rest.is_empty() {
            return None;
        }
        reader.fields.resolve(self.style, fill)
    }
}

/// What a text gave so far.
#[derive(Debug, Clone)]
struct Reader {
    names: Names,
    any_case: bool,
    fields: Fields,
}

impl Reader {
    /// Reads `items` from the start of `text`; the text left.
    fn sequence<'t>(&mut self, items: &[Item], mut text: &'t str) -> Option<&'t str> {
        for (at, item) in items.iter().enumerate() {
            text = match item {
                Item::Number(number) => self.number(*number, text, reserved(&items[at + 1..]))?,
                Item::Optional(section) => {
                    let mut tried = self.clone();
                    match tried.sequence(section, text) {
                        Some(rest) => {
                            *self = tried;
                            rest
                        }
                        None => text,
                    }
                }
                item => self.one(item, text)?,
            };
        }
        Some(text)
    }

    /// Reads one piece that is no number and no section.
    fn one<'t>(&mut self, item: &Item, text: &'t str) -> Option<&'t str> {
        match item {
            Item::Text(literal) => {
                let start = text.get(..literal.len())?;
                let matches =
                    start == literal || (self.any_case && start.eq_ignore_ascii_case(literal));
                matches.then(|| &text[literal.len()..])
            }
            Item::AnyCase => {
                self.any_case = true;
                Some(text)
            }
            Item::ShortYear => {
                let (digits, rest) = digits(text, 2, 2)?;
                self.fields.year = digits.parse::<i64>().ok().map(|year| 2000 + year);
                Some(rest)
            }
            Item::Fraction { least, most } => {
                let (digits, rest) = digits(text, *least, *most)?;
                self.fields.nanos = format!("{digits:0<9}").parse().ok();
                Some(rest)
            }
            Item::Name('M', width) => {
                let (at, rest) = named(text, &MONTHS, *width, self.names)?;
                self.fields.month = Some(i64::try_from(at).ok()? + 1);
                Some(rest)
            }
            Item::Name(_, width) => named(text, &DAYS, *width, self.names).map(|(_, rest)| rest),
            Item::Half => {
                let half = text.get(..2)?;
                let pm = match (half, self.names) {
                    ("AM", _) => false,
                    ("PM", _) => true,
                    (half, Names::English) if half.eq_ignore_ascii_case("am") => false,
                    (half, Names::English) if half.eq_ignore_ascii_case("pm") => true,
                    _ => return None,
                };
                self.fields.pm = Some(pm);
                Some(&text[2..])
            }
            Item::Offset(letter, width) => {
                let (offset, rest) = offset(*letter, *width, text)?;
                self.fields.zone = Some(Zone::Fixed(offset));
                Some(rest)
            }
            Item::Zone(form) => {
                let (zone, rest) = zone(*form, text, self.any_case)?;
                self.fields.zone = Some(zone);
                Some(rest)
            }
            Item::Number(_) | Item::Optional(_) => None,
        }
    }

    /// Reads a number that leaves `reserved` digits to those after it.
    fn number<'t>(&mut self, number: Number, text: &'t str, reserved: usize) -> Option<&'t str> {
        let (sign, unsigned) = match (text.bytes().next()?, number.sign) {
            (b'-', Sign::Minus | Sign::PastLeast) => (Some(-1), &text[1..]),
            (b'+', Sign::PastLeast) => (Some(1), &text[1..]),
            _ => (None, text),
        };
        let run = unsigned.bytes().take_while(u8::is_ascii_digit).count();
        let most = number
            .most
            .min(run.saturating_sub(reserved))
            .max(number.least.min(run));
        let (digits, rest) = digits(unsigned, number.least, most)?;
        let value: i64 = digits.parse().ok()?;
        let fits = match sign {
            Some(-1) => value != 0,
            sign if number.sign == Sign::PastLeast => {
                sign.is_some() == (digits.len() > number.least)
            }
            _ => true,
        };
        if !fits {
            return None;
        }
        let value = value * sign.unwrap_or(1);
        *self.fields.slot(number.field)? = Some(value);
        Some(rest)
    }
}

/// The digits that the fixed-width numbers right after a number take, so that the number leaves them.
fn reserved(after: &[Item]) -> usize {
    after
        .iter()
        .map_while(|item| match item {
            Item::Number(number) => number.fixed(),
            Item::ShortYear => Some(2),
            Item::Fraction { least, most } => (least == most).then_some(*least),
            _ => None,
        })
        .sum()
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
    let (sign, hours, rest) = hours(text)?;
    let (minutes, rest) = match (letter, width) {
        ('Z', 1..=3) | ('X' | 'x', 2) => digits(rest, 2, 2)?,
        ('X' | 'x', 1) => digits(rest, 2, 2).unwrap_or(("0", rest)),
        _ => digits(rest.strip_prefix(':')?, 2, 2)?,
    };
    Some((sign * seconds(hours, minutes, "0")? * 1000, rest))
}

/// A sign and two digits at the start of `text`, and the text after them.
fn hours(text: &str) -> Option<(i64, &str, &str)> {
    let sign = match text.bytes().next()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, rest) = digits(&text[1..], 2, 2)?;
    Some((sign, hours, rest))
}

/// The seconds of an offset; Java takes up to 18 hours.
fn seconds(hours: &str, minutes: &str, seconds: &str) -> Option<i64> {
    let [hours, minutes, seconds] = [hours, minutes, seconds].map(|part| part.parse::<i64>().ok());
    let (minutes, seconds) = (minutes?, seconds?);
    let total = (hours? * 60 + minutes) * 60 + seconds;
    (minutes <= 59 && seconds <= 59 && total <= 18 * 3600).then_some(total)
}

/// The zone at the start of `text` in `form`, and the text after it. A name takes all of the text.
fn zone(form: ZoneForm, text: &str, any_case: bool) -> Option<(Zone, &str)> {
    if let Some(rest) = text.strip_prefix('Z') {
        return Some((Zone::UTC, rest));
    }
    if any_case && let Some(rest) = text.strip_prefix('z') {
        return Some((Zone::UTC, rest));
    }
    // `UTC+02:00` is an offset too.
    let offset = ["UTC", "GMT", "UT"]
        .into_iter()
        .filter(|_| form == ZoneForm::Any)
        .find_map(|prefix| text.strip_prefix(prefix))
        .filter(|rest| rest.starts_with(['+', '-']));
    let Some((sign, hour, rest)) = hours(offset.unwrap_or(text)) else {
        let named = form == ZoneForm::Any
            && offset.is_none()
            && text.starts_with(|ch: char| ch.is_ascii_alphabetic());
        return Zone::parse(text).filter(|_| named).map(|zone| (zone, ""));
    };
    let (minute, second, rest) = if let Some(rest) = rest.strip_prefix(':') {
        let (minute, rest) = digits(rest, 2, 2)?;
        match rest.strip_prefix(':') {
            Some(rest) if form == ZoneForm::Any => {
                let (second, rest) = digits(rest, 2, 2)?;
                (minute, second, rest)
            }
            _ => (minute, "0", rest),
        }
    } else if form == ZoneForm::Colon {
        return None;
    } else {
        let (minute, rest) = digits(rest, 2, 2).unwrap_or(("0", rest));
        (minute, "0", rest)
    };
    let offset = sign * seconds(hour, minute, second)? * 1000;
    Some((Zone::Fixed(offset), rest))
}
