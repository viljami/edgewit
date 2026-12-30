//! `ChronoUnit`.

use super::{DAY, SECOND, Seconds};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    Nanos,
    Micros,
    Millis,
    Seconds,
    Minutes,
    Hours,
    HalfDays,
    Days,
    Weeks,
    Months,
    Years,
    Decades,
    Centuries,
    Millennia,
    Eras,
    Forever,
}

/// How many seconds Java says a year has.
const YEAR: i64 = 31_556_952;

impl Unit {
    /// Each with the name of its constant and the one that it is shown by.
    pub(crate) const ALL: [(Self, &'static str, &'static str); 16] = [
        (Self::Nanos, "NANOS", "Nanos"),
        (Self::Micros, "MICROS", "Micros"),
        (Self::Millis, "MILLIS", "Millis"),
        (Self::Seconds, "SECONDS", "Seconds"),
        (Self::Minutes, "MINUTES", "Minutes"),
        (Self::Hours, "HOURS", "Hours"),
        (Self::HalfDays, "HALF_DAYS", "HalfDays"),
        (Self::Days, "DAYS", "Days"),
        (Self::Weeks, "WEEKS", "Weeks"),
        (Self::Months, "MONTHS", "Months"),
        (Self::Years, "YEARS", "Years"),
        (Self::Decades, "DECADES", "Decades"),
        (Self::Centuries, "CENTURIES", "Centuries"),
        (Self::Millennia, "MILLENNIA", "Millennia"),
        (Self::Eras, "ERAS", "Eras"),
        (Self::Forever, "FOREVER", "Forever"),
    ];

    fn listed(self) -> (i64, &'static str, &'static str) {
        let mut all = (0..).zip(Self::ALL);
        let found = all.find(|(_, (unit, ..))| *unit == self);
        found.map_or((0, "", ""), |(at, (_, name, shown))| (at, name, shown))
    }

    pub(crate) fn name(self) -> &'static str {
        self.listed().1
    }

    pub(crate) fn place(self) -> i64 {
        self.listed().0
    }

    /// `Days`
    pub(crate) fn shown(self) -> &'static str {
        self.listed().2
    }

    pub(crate) fn is_of_days(self) -> bool {
        self >= Self::Days && self != Self::Forever
    }

    pub(crate) fn is_of_time(self) -> bool {
        self < Self::Days
    }

    /// In nanoseconds, up to a day.
    pub(crate) const fn nanos(self) -> Option<i64> {
        Some(match self {
            Self::Nanos => 1,
            Self::Micros => 1000,
            Self::Millis => 1_000_000,
            Self::Seconds => SECOND,
            Self::Minutes => 60 * SECOND,
            Self::Hours => 3600 * SECOND,
            Self::HalfDays => DAY / 2,
            Self::Days => DAY,
            _ => return None,
        })
    }

    /// How many months it has.
    pub(crate) const fn months(self) -> Option<i64> {
        Some(match self {
            Self::Months => 1,
            Self::Years => 12,
            Self::Decades => 120,
            Self::Centuries => 1200,
            Self::Millennia => 12_000,
            _ => return None,
        })
    }

    /// How long it is, or about how long.
    pub(crate) fn duration(self) -> Seconds {
        let (seconds, nanos) = match self {
            Self::Weeks => (7 * 86_400, 0),
            Self::Months => (YEAR / 12, 0),
            Self::Years => (YEAR, 0),
            Self::Decades => (YEAR * 10, 0),
            Self::Centuries => (YEAR * 100, 0),
            Self::Millennia => (YEAR * 1000, 0),
            Self::Eras => (YEAR * SECOND, 0),
            Self::Forever => (i64::MAX, SECOND - 1),
            _ => {
                let nanos = self.nanos().unwrap_or_default();
                (nanos / SECOND, nanos % SECOND)
            }
        };
        Seconds { seconds, nanos }
    }
}
