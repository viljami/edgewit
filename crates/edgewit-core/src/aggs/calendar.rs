//! `date_histogram` keys in UTC: the start of the calendar unit (weeks start on Monday) or of the fixed interval a
//! time falls in, and the key after one.

use super::{
    request::{Calendar, Interval},
    zone::Zone,
};
use crate::date_format::{civil_from_days, days_from_civil};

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

#[cfg(test)]
mod tests;
