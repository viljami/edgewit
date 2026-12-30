//! Reading text with a pattern.

use super::{
    Item, Locale, Number, Parsed, Pattern, Sign, ZoneForm, fields::Fields, offset,
    resolve::first_short_week_year, zone_name,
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
        let mut reader = Reader::new(self.locale);
        let rest = reader.sequence(&self.items, text)?;
        if !rest.is_empty() {
            return None;
        }
        let by_day_of_year = has_day_of_year(&self.items);
        reader
            .fields
            .resolve(self.style, fill, self.locale.week, by_day_of_year)
    }
}

/// What a text gave so far.
#[derive(Debug, Clone)]
pub(super) struct Reader {
    locale: Locale,
    any_case: bool,
    pub fields: Fields,
    /// How many bytes were left after the last piece that fits.
    pub left: usize,
}

impl Reader {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            any_case: false,
            fields: Fields::default(),
            left: usize::MAX,
        }
    }

    /// Reads `items` from the start of `text`; the text left.
    pub fn sequence<'t>(&mut self, items: &[Item], mut text: &'t str) -> Option<&'t str> {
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
            self.left = text.len();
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
            Item::ShortYear(field) => {
                let (digits, rest) = digits(text, 2, 2)?;
                let first = match field {
                    'x' => first_short_week_year(self.locale.week),
                    _ => 2000,
                };
                let year = first + (digits.parse::<i64>().ok()? - first).rem_euclid(100);
                self.fields.agree_on(*field, year)?;
                Some(rest)
            }
            Item::Fraction { least, most } => {
                let (digits, rest) = digits(text, *least, *most)?;
                let nanos = format!("{digits:0<9}").parse().ok()?;
                self.fields.agree_on('n', nanos)?;
                Some(rest)
            }
            Item::Name(letter, width) => {
                let (at, rest) = named(text, self.locale.names(*letter, *width))?;
                let (field, first) = match letter {
                    'G' => ('G', 0),
                    'Q' | 'q' => ('Q', 1),
                    'M' | 'L' => ('M', 1),
                    _ => ('E', 1),
                };
                self.fields
                    .agree_on(field, i64::try_from(at).ok()? + first)?;
                Some(rest)
            }
            Item::Half => {
                let (half, rest) = named(text, self.locale.names('a', 1))?;
                self.fields.agree_on('a', i64::try_from(half).ok()?)?;
                Some(rest)
            }
            Item::Offset(letter, width) => {
                let (offset, rest) = offset::read(*letter, *width, text)?;
                (*self.fields.offset.get_or_insert(offset) == offset).then_some(rest)
            }
            Item::ZoneId | Item::ZoneName => {
                let names = (*item == Item::ZoneName).then_some(self.locale);
                let (zone, rest) = zone_name::read(text, names)?;
                self.fields.zone = Some(zone);
                Some(rest)
            }
            Item::Padded(width, item) => {
                let (padded, rest) = text.split_at_checked(*width)?;
                let left =
                    self.sequence(std::slice::from_ref(item), padded.trim_start_matches(' '))?;
                left.is_empty().then_some(rest)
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
        self.fields.agree_on(number.field, value)?;
        Some(rest)
    }
}

/// The digits that the fixed-width numbers right after a number take, so that the number leaves them.
fn reserved(after: &[Item]) -> usize {
    after
        .iter()
        .map_while(|item| match item {
            Item::Number(number) => number.fixed(),
            Item::ShortYear(_) => Some(2),
            Item::Fraction { least, most } => (least == most).then_some(*least),
            _ => None,
        })
        .sum()
}

/// From `least` to `most` ASCII digits at the start of `text`, as many as there are, and the text after them.
pub(super) fn digits(text: &str, least: usize, most: usize) -> Option<(&str, &str)> {
    let len = text
        .bytes()
        .take(most)
        .take_while(u8::is_ascii_digit)
        .count();
    (len >= least && len > 0).then(|| text.split_at(len))
}

/// The position of the longest name in `names` that `text` starts with, the last of equal ones as in Java, and the
/// text after it.
fn named<'t>(text: &'t str, names: &[&str]) -> Option<(usize, &'t str)> {
    let found = names
        .iter()
        .enumerate()
        .filter_map(|(at, name)| Some((at, text.strip_prefix(name)?)));
    found.rev().min_by_key(|(_, rest)| rest.len())
}

/// Whether one of `items` reads the day of the year.
fn has_day_of_year(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Number(number) => number.field == 'D',
        Item::Optional(section) => has_day_of_year(section),
        Item::Padded(_, item) => has_day_of_year(std::slice::from_ref(item)),
        _ => false,
    })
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
    let offset = sign * offset::millis(hour, minute, second)?;
    Some((Zone::Fixed(offset), rest))
}
