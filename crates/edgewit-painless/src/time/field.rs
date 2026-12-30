//! `ChronoField`, and the quarters and weeks of `IsoFields`.

use super::{DAY, SECOND, invalid, unit::Unit};
use crate::fault::Fault;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    NanoOfSecond,
    NanoOfDay,
    MicroOfSecond,
    MicroOfDay,
    MilliOfSecond,
    MilliOfDay,
    SecondOfMinute,
    SecondOfDay,
    MinuteOfHour,
    MinuteOfDay,
    HourOfAmPm,
    ClockHourOfAmPm,
    HourOfDay,
    ClockHourOfDay,
    AmPmOfDay,
    DayOfWeek,
    AlignedDayOfWeekInMonth,
    AlignedDayOfWeekInYear,
    DayOfMonth,
    DayOfYear,
    EpochDay,
    AlignedWeekOfMonth,
    AlignedWeekOfYear,
    MonthOfYear,
    ProlepticMonth,
    YearOfEra,
    Year,
    Era,
    InstantSeconds,
    OffsetSeconds,
    DayOfQuarter,
    QuarterOfYear,
    WeekOfWeekBasedYear,
    WeekBasedYear,
}

/// The least and the greatest value of a field, and the greatest one that it always may have if that is another.
type Range = (i64, i64, i64);

const YEAR: i64 = 999_999_999;

/// How a field is listed: itself, the name of its constant, the one that it is shown by, and its range.
type Listed = (Field, &'static str, &'static str, Range);

const fn to(greatest: i64) -> Range {
    (0, greatest, greatest)
}

const fn from_one(greatest: i64) -> Range {
    (1, greatest, greatest)
}

impl Field {
    /// The first 30 are constants of `ChronoField`.
    pub(crate) const ALL: [Listed; 34] = [
        (
            Self::NanoOfSecond,
            "NANO_OF_SECOND",
            "NanoOfSecond",
            to(SECOND - 1),
        ),
        (Self::NanoOfDay, "NANO_OF_DAY", "NanoOfDay", to(DAY - 1)),
        (
            Self::MicroOfSecond,
            "MICRO_OF_SECOND",
            "MicroOfSecond",
            to(999_999),
        ),
        (
            Self::MicroOfDay,
            "MICRO_OF_DAY",
            "MicroOfDay",
            to(DAY / 1000 - 1),
        ),
        (
            Self::MilliOfSecond,
            "MILLI_OF_SECOND",
            "MilliOfSecond",
            to(999),
        ),
        (
            Self::MilliOfDay,
            "MILLI_OF_DAY",
            "MilliOfDay",
            to(DAY / 1_000_000 - 1),
        ),
        (
            Self::SecondOfMinute,
            "SECOND_OF_MINUTE",
            "SecondOfMinute",
            to(59),
        ),
        (
            Self::SecondOfDay,
            "SECOND_OF_DAY",
            "SecondOfDay",
            to(86_399),
        ),
        (Self::MinuteOfHour, "MINUTE_OF_HOUR", "MinuteOfHour", to(59)),
        (Self::MinuteOfDay, "MINUTE_OF_DAY", "MinuteOfDay", to(1439)),
        (Self::HourOfAmPm, "HOUR_OF_AMPM", "HourOfAmPm", to(11)),
        (
            Self::ClockHourOfAmPm,
            "CLOCK_HOUR_OF_AMPM",
            "ClockHourOfAmPm",
            from_one(12),
        ),
        (Self::HourOfDay, "HOUR_OF_DAY", "HourOfDay", to(23)),
        (
            Self::ClockHourOfDay,
            "CLOCK_HOUR_OF_DAY",
            "ClockHourOfDay",
            from_one(24),
        ),
        (Self::AmPmOfDay, "AMPM_OF_DAY", "AmPmOfDay", to(1)),
        (Self::DayOfWeek, "DAY_OF_WEEK", "DayOfWeek", from_one(7)),
        (
            Self::AlignedDayOfWeekInMonth,
            "ALIGNED_DAY_OF_WEEK_IN_MONTH",
            "AlignedDayOfWeekInMonth",
            from_one(7),
        ),
        (
            Self::AlignedDayOfWeekInYear,
            "ALIGNED_DAY_OF_WEEK_IN_YEAR",
            "AlignedDayOfWeekInYear",
            from_one(7),
        ),
        (Self::DayOfMonth, "DAY_OF_MONTH", "DayOfMonth", (1, 31, 28)),
        (Self::DayOfYear, "DAY_OF_YEAR", "DayOfYear", (1, 366, 365)),
        (
            Self::EpochDay,
            "EPOCH_DAY",
            "EpochDay",
            (-365_243_219_162, 365_241_780_471, 365_241_780_471),
        ),
        (
            Self::AlignedWeekOfMonth,
            "ALIGNED_WEEK_OF_MONTH",
            "AlignedWeekOfMonth",
            (1, 5, 4),
        ),
        (
            Self::AlignedWeekOfYear,
            "ALIGNED_WEEK_OF_YEAR",
            "AlignedWeekOfYear",
            from_one(53),
        ),
        (
            Self::MonthOfYear,
            "MONTH_OF_YEAR",
            "MonthOfYear",
            from_one(12),
        ),
        (
            Self::ProlepticMonth,
            "PROLEPTIC_MONTH",
            "ProlepticMonth",
            (-YEAR * 12, YEAR * 12 + 11, YEAR * 12 + 11),
        ),
        (
            Self::YearOfEra,
            "YEAR_OF_ERA",
            "YearOfEra",
            (1, YEAR + 1, YEAR),
        ),
        (Self::Year, "YEAR", "Year", (-YEAR, YEAR, YEAR)),
        (Self::Era, "ERA", "Era", to(1)),
        (
            Self::InstantSeconds,
            "INSTANT_SECONDS",
            "InstantSeconds",
            (i64::MIN, i64::MAX, i64::MAX),
        ),
        (
            Self::OffsetSeconds,
            "OFFSET_SECONDS",
            "OffsetSeconds",
            (-64_800, 64_800, 64_800),
        ),
        (
            Self::DayOfQuarter,
            "DAY_OF_QUARTER",
            "DayOfQuarter",
            (1, 92, 90),
        ),
        (
            Self::QuarterOfYear,
            "QUARTER_OF_YEAR",
            "QuarterOfYear",
            from_one(4),
        ),
        (
            Self::WeekOfWeekBasedYear,
            "WEEK_OF_WEEK_BASED_YEAR",
            "WeekOfWeekBasedYear",
            (1, 53, 52),
        ),
        (
            Self::WeekBasedYear,
            "WEEK_BASED_YEAR",
            "WeekBasedYear",
            (-YEAR, YEAR, YEAR),
        ),
    ];

    fn listed(self) -> (i64, Listed) {
        let mut all = (0..).zip(Self::ALL);
        let found = all.find(|(_, (field, ..))| *field == self);
        found.unwrap_or((0, Self::ALL[0]))
    }

    pub(crate) fn name(self) -> &'static str {
        self.listed().1.1
    }

    /// Its place among the constants of its class.
    pub(crate) fn place(self) -> i64 {
        let at = self.listed().0;
        if at < 30 { at } else { at - 30 }
    }

    /// `DayOfMonth`
    pub(crate) fn shown(self) -> &'static str {
        self.listed().1.2
    }

    pub(crate) const fn class(self) -> &'static str {
        match self {
            Self::DayOfQuarter
            | Self::QuarterOfYear
            | Self::WeekOfWeekBasedYear
            | Self::WeekBasedYear => "java.time.temporal.IsoFields.Field",
            _ => "java.time.temporal.ChronoField",
        }
    }

    /// The unit that a `ChronoField` counts, and the one it starts again in.
    pub(crate) const fn units(self) -> (Unit, Unit) {
        match self {
            Self::NanoOfSecond => (Unit::Nanos, Unit::Seconds),
            Self::NanoOfDay => (Unit::Nanos, Unit::Days),
            Self::MicroOfSecond => (Unit::Micros, Unit::Seconds),
            Self::MicroOfDay => (Unit::Micros, Unit::Days),
            Self::MilliOfSecond => (Unit::Millis, Unit::Seconds),
            Self::MilliOfDay => (Unit::Millis, Unit::Days),
            Self::SecondOfMinute => (Unit::Seconds, Unit::Minutes),
            Self::SecondOfDay => (Unit::Seconds, Unit::Days),
            Self::MinuteOfHour => (Unit::Minutes, Unit::Hours),
            Self::MinuteOfDay => (Unit::Minutes, Unit::Days),
            Self::HourOfAmPm | Self::ClockHourOfAmPm => (Unit::Hours, Unit::HalfDays),
            Self::HourOfDay | Self::ClockHourOfDay => (Unit::Hours, Unit::Days),
            Self::AmPmOfDay => (Unit::HalfDays, Unit::Days),
            Self::DayOfWeek | Self::AlignedDayOfWeekInMonth | Self::AlignedDayOfWeekInYear => {
                (Unit::Days, Unit::Weeks)
            }
            Self::DayOfMonth => (Unit::Days, Unit::Months),
            Self::DayOfYear | Self::DayOfQuarter => (Unit::Days, Unit::Years),
            Self::AlignedWeekOfMonth => (Unit::Weeks, Unit::Months),
            Self::AlignedWeekOfYear | Self::WeekOfWeekBasedYear => (Unit::Weeks, Unit::Years),
            Self::MonthOfYear | Self::QuarterOfYear => (Unit::Months, Unit::Years),
            Self::EpochDay => (Unit::Days, Unit::Forever),
            Self::ProlepticMonth => (Unit::Months, Unit::Forever),
            Self::YearOfEra | Self::Year | Self::WeekBasedYear => (Unit::Years, Unit::Forever),
            Self::Era => (Unit::Eras, Unit::Forever),
            Self::InstantSeconds | Self::OffsetSeconds => (Unit::Seconds, Unit::Forever),
        }
    }

    pub(crate) fn is_of_time(self) -> bool {
        self.listed().0 < 15
    }

    pub(crate) fn is_of_days(self) -> bool {
        !self.is_of_time() && !matches!(self, Self::InstantSeconds | Self::OffsetSeconds)
    }

    /// Whether `get` refuses it, for its values do not fit in an `int`.
    pub(crate) const fn is_long(self) -> bool {
        matches!(
            self,
            Self::NanoOfDay
                | Self::MicroOfDay
                | Self::EpochDay
                | Self::ProlepticMonth
                | Self::InstantSeconds
        )
    }

    pub(crate) fn range(self) -> Range {
        self.listed().1.3
    }

    /// `1 - 28/31`
    pub(crate) fn shown_range(self) -> String {
        let (least, greatest, always) = self.range();
        if always == greatest {
            format!("{least} - {greatest}")
        } else {
            format!("{least} - {always}/{greatest}")
        }
    }

    /// `value`, if the field may have it.
    ///
    /// # Errors
    ///
    /// Java's `DateTimeException`.
    pub(crate) fn check(self, value: i64) -> Result<i64, Fault> {
        let (least, greatest, _) = self.range();
        if (least..=greatest).contains(&value) {
            return Ok(value);
        }
        Err(invalid(format!(
            "Invalid value for {} (valid values {}): {value}",
            self.shown(),
            self.shown_range()
        )))
    }
}
