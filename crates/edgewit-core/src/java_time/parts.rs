//! What a value needs to have for a pattern to write it: a date has no hours, and a time of day no month.

use std::borrow::Cow;

use super::{Item, Locale, Pattern, read::Reader};
use crate::date_format::Fill;

/// Which parts a value has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Has {
    pub date: bool,
    pub clock: bool,
    pub offset: bool,
}

/// What a value lacks for a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lacks {
    /// By Java's name.
    Field(&'static str),
    Zone,
}

/// What a pattern read of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parts {
    /// In milliseconds since 1970, as if it were UTC.
    pub local: i64,
    /// Past the millisecond.
    pub nanos: u32,
    pub has: Has,
    /// In milliseconds.
    pub offset: i64,
    /// The name of the zone, if the text has one.
    pub zone: Option<String>,
}

/// Why a text was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unread {
    /// It does not go on as the pattern does from this byte on.
    At(usize),
    /// Nothing is wrong up to this byte, but there is more.
    More(usize),
    /// Its parts make no date.
    Unfit,
}

/// What a letter of a pattern stands for in Java, and whether that is part of a time of day.
const fn meaning(letter: char) -> (&'static str, bool) {
    match letter {
        'G' => ("Era", false),
        'u' => ("Year", false),
        'y' => ("YearOfEra", false),
        'Q' | 'q' => ("QuarterOfYear", false),
        'M' | 'L' => ("MonthOfYear", false),
        'D' => ("DayOfYear", false),
        'd' => ("DayOfMonth", false),
        'F' => ("AlignedWeekOfMonth", false),
        'g' => ("ModifiedJulianDay", false),
        'x' => ("WeekBasedYear", false),
        'H' => ("HourOfDay", true),
        'k' => ("ClockHourOfDay", true),
        'K' => ("HourOfAmPm", true),
        'h' => ("ClockHourOfAmPm", true),
        'a' => ("AmPmOfDay", true),
        'm' => ("MinuteOfHour", true),
        's' => ("SecondOfMinute", true),
        'n' => ("NanoOfSecond", true),
        'A' => ("MilliOfDay", true),
        'N' => ("NanoOfDay", true),
        _ => ("DayOfWeek", false),
    }
}

impl Has {
    fn field(self, letter: char) -> Result<(), Lacks> {
        let (name, is_of_clock) = meaning(letter);
        if if is_of_clock { self.clock } else { self.date } {
            Ok(())
        } else {
            Err(Lacks::Field(name))
        }
    }

    fn item(self, item: &Item) -> Result<(), Lacks> {
        match item {
            Item::Number(number) => self.field(number.field),
            Item::ShortYear(letter) | Item::Name(letter, _) => self.field(*letter),
            Item::Fraction { .. } => self.field('n'),
            Item::Half => self.field('a'),
            Item::Offset(..) | Item::Zone(_) if !self.offset => Err(Lacks::Field("OffsetSeconds")),
            Item::ZoneId | Item::ZoneName if !self.offset => Err(Lacks::Zone),
            Item::Padded(_, item) => self.item(item),
            Item::Optional(items) => items.iter().try_for_each(|item| self.item(item)),
            _ => Ok(()),
        }
    }

    /// `items` without the `[sections]` that this cannot fill.
    fn fitted(self, items: &[Item]) -> Result<Vec<Item>, Lacks> {
        let mut fitted = Vec::new();
        for item in items {
            match item {
                Item::Optional(section) => {
                    if let Ok(section) = self.fitted(section) {
                        fitted.push(Item::Optional(section));
                    }
                }
                item => {
                    self.item(item)?;
                    fitted.push(item.clone());
                }
            }
        }
        Ok(fitted)
    }
}

impl Pattern {
    /// The pattern for a value that has only some parts, without the `[sections]` that need others.
    ///
    /// # Errors
    ///
    /// What the value lacks for the rest.
    pub(crate) fn fitted(&self, has: Has) -> Result<Cow<'_, Self>, Lacks> {
        if self.items.iter().all(|item| has.item(item).is_ok()) {
            return Ok(Cow::Borrowed(self));
        }
        let items = has.fitted(&self.items)?;
        Ok(Cow::Owned(Self::of(items, self.locale, self.style)))
    }

    /// `text` read with the pattern, and which parts of a date it has.
    ///
    /// # Errors
    ///
    /// Why the text does not fit.
    pub(crate) fn parts(&self, text: &str) -> Result<Parts, Unread> {
        let mut reader = Reader::new(self.locale);
        let rest = reader.sequence(&self.items, text);
        let rest = rest.ok_or(Unread::At(text.len().saturating_sub(reader.left)))?;
        if !rest.is_empty() {
            return Err(Unread::More(text.len() - rest.len()));
        }
        let fields = reader.fields;
        let any = |letters: &str| letters.chars().any(|letter| fields.get(letter).is_some());
        let has = Has {
            date: any("uyx") && any("dDEe") || any("g"),
            clock: any("HkAN") || any("Kh") && any("a"),
            offset: fields.offset.is_some() || fields.zone.is_some(),
        };
        let zone = fields.zone.as_ref().map(crate::aggs::zone::Zone::id);
        let read = fields.resolve(self.style, Fill::Start, self.locale.week, false);
        let read = read.ok_or(Unread::Unfit)?;
        let (at, offset) = match read.parsed {
            super::Parsed::Offset(at, offset) => (at, offset),
            super::Parsed::Instant(at) | super::Parsed::Local(at) => (at, 0),
        };
        Ok(Parts {
            local: at + offset,
            nanos: read.nanos,
            has,
            offset,
            zone,
        })
    }
}

impl Locale {
    /// The name that `width` times `letter` stand for of the month or the day at `at`, from 0.
    pub(crate) fn name(self, letter: char, width: usize, at: usize) -> Option<&'static str> {
        self.names(letter, width).get(at).copied()
    }
}
