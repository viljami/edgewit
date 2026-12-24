//! The units of time that `INTERVAL`, `EXTRACT`, `TIMESTAMPADD` and `TIMESTAMPDIFF` count in.

use jiff::{Span, civil::DateTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unit {
    Microsecond,
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Unit {
    /// The unit `name` names, in any case.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "MICROSECOND" => Self::Microsecond,
            "SECOND" => Self::Second,
            "MINUTE" => Self::Minute,
            "HOUR" => Self::Hour,
            "DAY" => Self::Day,
            "WEEK" => Self::Week,
            "MONTH" => Self::Month,
            "QUARTER" => Self::Quarter,
            "YEAR" => Self::Year,
            _ => return None,
        })
    }

    /// The span of `count` of the unit, `None` past what a date can hold.
    fn span(self, count: i64) -> Option<Span> {
        let span = Span::new();
        match self {
            Self::Microsecond => span.try_microseconds(count),
            Self::Second => span.try_seconds(count),
            Self::Minute => span.try_minutes(count),
            Self::Hour => span.try_hours(count),
            Self::Day => span.try_days(count),
            Self::Week => span.try_weeks(count),
            Self::Month => span.try_months(count),
            Self::Quarter => span.try_months(count.checked_mul(3)?),
            Self::Year => span.try_years(count),
        }
        .ok()
    }

    /// `count` units after `start`, a day past the month's end the month's last; `None` past the years a date has.
    #[must_use]
    pub fn after(self, start: DateTime, count: i64) -> Option<DateTime> {
        start.checked_add(self.span(count)?).ok()
    }

    /// How many whole units lie from `start` to `end`, negative when `end` is before.
    #[must_use]
    pub fn between(self, start: DateTime, end: DateTime) -> i64 {
        let micros = || start.duration_until(end).as_micros();
        let whole = |size: i128| i64::try_from(micros() / size).unwrap_or_default();
        match self {
            Self::Microsecond => whole(1),
            Self::Second => whole(1_000_000),
            Self::Minute => whole(60_000_000),
            Self::Hour => whole(3_600_000_000),
            Self::Day => whole(86_400_000_000),
            Self::Week => whole(7 * 86_400_000_000),
            Self::Month => months(start, end),
            Self::Quarter => months(start, end) / 3,
            Self::Year => months(start, end) / 12,
        }
    }
}

/// The whole months from `start` to `end`: the last counts once its day and time are reached.
fn months(start: DateTime, end: DateTime) -> i64 {
    let month = |at: DateTime| i64::from(at.year()) * 12 + i64::from(at.month());
    let place = |at: DateTime| (at.day(), at.time());
    let count = month(end) - month(start);
    if count > 0 && place(end) < place(start) {
        count - 1
    } else if count < 0 && place(end) > place(start) {
        count + 1
    } else {
        count
    }
}

#[cfg(test)]
mod tests;
