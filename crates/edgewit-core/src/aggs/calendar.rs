//! `date_histogram` keys in UTC: the start of the calendar unit (weeks start on Monday) or of the fixed interval a
//! time falls in, and the key after one.

use super::{
    body,
    request::{Calendar, Interval},
    zone::Zone,
};
use crate::{
    date_format::{civil_from_days, days_from_civil},
    units,
};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 3_600_000;
pub const DAY: i64 = 86_400_000;

/// The key of the bucket `millis` falls in.
#[must_use]
pub fn round(interval: Interval, millis: i64) -> i64 {
    match interval {
        Interval::Fixed(span) => millis.div_euclid(span) * span,
        Interval::Calendar(Calendar::Minute) => millis.div_euclid(MINUTE) * MINUTE,
        Interval::Calendar(Calendar::Hour) => millis.div_euclid(HOUR) * HOUR,
        Interval::Calendar(Calendar::Day) => millis.div_euclid(DAY) * DAY,
        Interval::Calendar(Calendar::Week) => {
            let day = millis.div_euclid(DAY);
            // 1970-01-01 was a Thursday, three days after a Monday.
            (day - (day + 3).rem_euclid(7)) * DAY
        }
        Interval::Calendar(unit @ (Calendar::Month | Calendar::Quarter | Calendar::Year)) => {
            let (year, month, _) = civil_from_days(millis.div_euclid(DAY));
            let month = match unit {
                Calendar::Year => 1,
                Calendar::Quarter => month - (month - 1) % 3,
                _ => month,
            };
            days_from_civil(year, month, 1) * DAY
        }
    }
}

/// The key of the bucket `millis` falls in, rounded in local time in `zone`.
#[must_use]
pub fn round_in(interval: Interval, zone: &Zone, millis: i64) -> i64 {
    if *zone == Zone::UTC {
        return round(interval, millis);
    }
    zone.to_utc(round(interval, millis + zone.offset_at(millis)))
}

/// The key of the bucket after the one keyed `key`, in local time in `zone`.
#[must_use]
pub fn next_in(interval: Interval, zone: &Zone, key: i64) -> i64 {
    if *zone == Zone::UTC {
        return next(interval, key);
    }
    zone.to_utc(next(interval, key + zone.offset_at(key)))
}

/// The key of the bucket after the one keyed `key`.
#[must_use]
pub fn next(interval: Interval, key: i64) -> i64 {
    let months = match interval {
        Interval::Fixed(span) => return key.saturating_add(span),
        Interval::Calendar(Calendar::Minute) => return key.saturating_add(MINUTE),
        Interval::Calendar(Calendar::Hour) => return key.saturating_add(HOUR),
        Interval::Calendar(Calendar::Day) => return key.saturating_add(DAY),
        Interval::Calendar(Calendar::Week) => return key.saturating_add(7 * DAY),
        Interval::Calendar(Calendar::Month) => 1,
        Interval::Calendar(Calendar::Quarter) => 3,
        Interval::Calendar(Calendar::Year) => 12,
    };
    let (year, month, _) = civil_from_days(key.div_euclid(DAY));
    let index = year * 12 + i64::from(month) - 1 + months;
    let month = u32::try_from(index.rem_euclid(12) + 1).unwrap_or(1);
    days_from_civil(index.div_euclid(12), month, 1) * DAY
}

/// The interval `given` of the parameter `kind`, `fixed_interval` or `calendar_interval`.
///
/// # Errors
///
/// OpenSearch's reason, as a request built without a body gives it.
pub fn parse(kind: &str, given: &str) -> Result<Interval, String> {
    if kind == "calendar_interval" {
        return body::calendar(given)
            .map(Interval::Calendar)
            .ok_or_else(|| {
                format!(
                    "The supplied interval [{given}] could not be parsed as a calendar interval."
                )
            });
    }
    if given.is_empty() {
        return Err("[interval] must not be null: [date_histogram]".to_owned());
    }
    if let Some(millis) = body::fixed(given) {
        return Ok(Interval::Fixed(millis));
    }
    let time = units::time_value("date_histogram.fixedInterval", given);
    let time = time.map_err(|error| error.reason)?;
    match time.map_or(0, |time| time.as_millis()) {
        0 => Err("Zero or negative time interval not supported".to_owned()),
        millis => Ok(Interval::Fixed(i64::try_from(millis).unwrap_or(i64::MAX))),
    }
}

/// Where the buckets of a `date_histogram` start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rounding<'a> {
    pub interval: Interval,
    /// How many milliseconds after its interval starts a bucket does.
    pub offset: i64,
    pub zone: &'a Zone,
}

impl Rounding<'_> {
    /// The key of the bucket `millis` falls in.
    #[must_use]
    pub fn round(self, millis: i64) -> i64 {
        // A range without an end lasts as long as there are numbers, and the interval around the last one longer.
        let millis = millis.clamp(i64::MIN / 2, i64::MAX / 2);
        self.shifted(self.bare(millis.saturating_sub(self.offset)))
    }

    /// The start of the interval `millis` falls in, whatever the offset.
    #[must_use]
    pub fn bare(self, millis: i64) -> i64 {
        round_in(self.interval, self.zone, millis)
    }

    /// The key of the bucket whose interval starts at `start`.
    #[must_use]
    pub fn shifted(self, start: i64) -> i64 {
        start.saturating_add(self.offset)
    }

    /// The key of the bucket after the one keyed `key`.
    #[must_use]
    pub fn next(self, key: i64) -> i64 {
        let start = key.saturating_sub(self.offset);
        self.shifted(next_in(self.interval, self.zone, start))
    }

    /// At least how many buckets there are from the one keyed `first` to the one keyed `last`.
    #[must_use]
    pub fn least_between(self, first: i64, last: i64) -> i64 {
        let longest = match self.interval {
            Interval::Fixed(span) => span,
            Interval::Calendar(Calendar::Minute) => MINUTE,
            Interval::Calendar(Calendar::Hour) => 2 * HOUR,
            Interval::Calendar(Calendar::Day) => 2 * DAY,
            Interval::Calendar(Calendar::Week) => 8 * DAY,
            Interval::Calendar(Calendar::Month) => 32 * DAY,
            Interval::Calendar(Calendar::Quarter) => 93 * DAY,
            Interval::Calendar(Calendar::Year) => 367 * DAY,
        };
        last.saturating_sub(first) / longest.max(1)
    }
}

#[cfg(test)]
mod tests;
