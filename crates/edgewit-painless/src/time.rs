//! Java's dates and times: what each of them holds, and what a script can do with it. A time zone's rules, and patterns, are
//! left to whoever runs the script ([`Limits::help`](crate::run::Limits)).
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/time/package-summary.html>

use std::{cell::Cell, sync::Arc};

use crate::fault::{Fault, thrown};

mod adjust;
pub(crate) mod change;
pub(crate) mod civil;
mod compare;
mod field;
mod get;
pub(crate) mod read;
mod show;
mod unit;
pub(crate) mod until;
pub(crate) mod zoned;

pub use adjust::Adjuster;
pub(crate) use civil::MONTHS;
pub(crate) use compare::compare;
pub use field::Field;
pub use show::{DAYS, json, offset as offset_text, text};
pub use unit::Unit;

pub(crate) const SECOND: i64 = 1_000_000_000;
pub(crate) const DAY: i64 = 86_400 * SECOND;

/// A date and a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Local {
    /// Since 1970-01-01.
    pub day: i64,
    /// Since midnight.
    pub nanos: i64,
}

/// A point in time, or a length of time: `nanos` go on from `seconds`, also from those below zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seconds {
    pub seconds: i64,
    pub nanos: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Zone {
    /// Seconds from UTC.
    Fixed(i32),
    /// `Europe/Helsinki`, `UTC`.
    Named(Arc<str>),
}

/// How a `DateTimeFormatter` writes and reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    Pattern(Arc<str>),
    /// One of the built-in formats, by the name of its constant.
    Named(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    pub form: Form,
    /// The tag of the language, empty for none.
    pub locale: Arc<str>,
    pub zone: Option<Zone>,
}

/// A value of `java.time`, and those of `java.util` that go with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Time {
    /// A `LocalDate`, in days since 1970-01-01.
    Date(i64),
    /// A `LocalTime`, in nanoseconds since midnight.
    Clock(i64),
    /// A `LocalDateTime`.
    Local(Local),
    /// An `OffsetDateTime`, with its seconds from UTC.
    Offset(Local, i32),
    Zoned(Local, i32, Zone),
    Instant(Seconds),
    Duration(Seconds),
    /// Years, months and days.
    Period([i32; 3]),
    Zone(Zone),
    /// From Monday, 1.
    Weekday(i64),
    /// From January, 1.
    Month(i64),
    Unit(Unit),
    Field(Field),
    Adjuster(Adjuster),
    Format(Format),
    /// A `TextStyle`, by its place.
    Style(usize),
    /// A `Locale`, by its tag.
    Locale(Arc<str>),
    /// A `java.util.Date`, in milliseconds since 1970-01-01.
    Old(Cell<i64>),
}

/// The names of the `TextStyle`s.
pub const STYLES: [&str; 6] = [
    "FULL",
    "FULL_STANDALONE",
    "SHORT",
    "SHORT_STANDALONE",
    "NARROW",
    "NARROW_STANDALONE",
];

impl Time {
    pub const UTC: Self = Self::Zone(Zone::Fixed(0));

    /// The milliseconds since 1970-01-01 of a point in time.
    #[must_use]
    pub fn millis(&self) -> Option<i64> {
        match self {
            Self::Zoned(local, offset, _) | Self::Offset(local, offset) => {
                local.instant(*offset).millis().ok()
            }
            Self::Instant(at) => at.millis().ok(),
            Self::Old(millis) => Some(millis.get()),
            _ => None,
        }
    }

    /// The date and time in UTC, `count` nanoseconds after the second `seconds`.
    #[must_use]
    pub fn utc(seconds: i64, nanos: i64) -> Self {
        Self::Zoned(Local::of(seconds, nanos), 0, Zone::Fixed(0))
    }

    /// Java's name of its class.
    #[must_use]
    pub const fn class(&self) -> &'static str {
        match self {
            Self::Date(_) => "java.time.LocalDate",
            Self::Clock(_) => "java.time.LocalTime",
            Self::Local(_) => "java.time.LocalDateTime",
            Self::Offset(..) => "java.time.OffsetDateTime",
            Self::Zoned(..) => "java.time.ZonedDateTime",
            Self::Instant(_) => "java.time.Instant",
            Self::Duration(_) => "java.time.Duration",
            Self::Period(_) => "java.time.Period",
            Self::Zone(Zone::Fixed(_)) => "java.time.ZoneOffset",
            Self::Zone(Zone::Named(_)) => "java.time.ZoneRegion",
            Self::Weekday(_) => "java.time.DayOfWeek",
            Self::Month(_) => "java.time.Month",
            Self::Unit(_) => "java.time.temporal.ChronoUnit",
            Self::Field(field) => field.class(),
            Self::Adjuster(_) => "java.time.temporal.TemporalAdjuster",
            Self::Format(_) => "java.time.format.DateTimeFormatter",
            Self::Style(_) => "java.time.format.TextStyle",
            Self::Locale(_) => "java.util.Locale",
            Self::Old(_) => "java.util.Date",
        }
    }

    /// The name of a constant of an `enum` and its place among the others.
    pub(crate) fn named(&self) -> Option<(&'static str, i64)> {
        let at = |names: &[&'static str], at: i64| {
            let name = names.get(usize::try_from(at).ok()?)?;
            Some((*name, at))
        };
        match self {
            Self::Weekday(day) => at(&DAYS, day - 1),
            Self::Month(month) => at(&MONTHS, month - 1),
            Self::Unit(unit) => Some((unit.name(), unit.place())),
            Self::Field(field) => Some((field.name(), field.place())),
            Self::Style(style) => at(&STYLES, i64::try_from(*style).ok()?),
            _ => None,
        }
    }
}

impl Local {
    /// The time in UTC, `nanos` after the second `seconds`.
    pub(crate) fn of(seconds: i64, nanos: i64) -> Self {
        Self {
            day: seconds.div_euclid(86_400),
            nanos: seconds.rem_euclid(86_400) * SECOND + nanos,
        }
    }

    /// The point in time that this is `offset` seconds from UTC.
    pub(crate) fn instant(self, offset: i32) -> Seconds {
        Seconds {
            seconds: self.day * 86_400 + self.nanos / SECOND - i64::from(offset),
            nanos: self.nanos % SECOND,
        }
    }
}

impl Seconds {
    /// Of a number of nanoseconds, if there are seconds enough.
    pub(crate) fn of(nanos: i128) -> Result<Self, Fault> {
        let second = i128::from(SECOND);
        let part = |of: i128| i64::try_from(of).map_err(|_| overflow());
        Ok(Self {
            seconds: part(nanos.div_euclid(second))?,
            nanos: part(nanos.rem_euclid(second))?,
        })
    }

    pub(crate) fn whole(self) -> i128 {
        i128::from(self.seconds) * i128::from(SECOND) + i128::from(self.nanos)
    }

    #[must_use]
    pub fn of_millis(millis: i64) -> Self {
        Self {
            seconds: millis.div_euclid(1000),
            nanos: millis.rem_euclid(1000) * 1_000_000,
        }
    }

    /// In milliseconds, without the rest.
    ///
    /// # Errors
    ///
    /// Java's for more than a `long` holds.
    pub fn millis(self) -> Result<i64, Fault> {
        long(self.whole().div_euclid(1_000_000))
    }
}

/// `of` as a `long`.
pub(crate) fn long(of: i128) -> Result<i64, Fault> {
    i64::try_from(of).map_err(|_| overflow())
}

pub(crate) fn overflow() -> Fault {
    thrown("ArithmeticException", "long overflow")
}

/// The refusal of a date that is none.
pub(crate) fn invalid(why: impl Into<String>) -> Fault {
    thrown("DateTimeException", why)
}

pub(crate) fn unsupported(what: &str, name: &str) -> Fault {
    let why = format!("Unsupported {what}: {name}");
    thrown("UnsupportedTemporalTypeException", why)
}
