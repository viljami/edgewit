//! The date that the fields read from a text give.

use super::{Parsed, Style, locale::Week, read::Read};
use crate::{
    aggs::zone::Zone,
    date_format::{Fill, civil_from_days, days_from_civil, month_length},
};

const MILLIS_PER_DAY: i64 = 86_400_000;
const NANOS_PER_MILLI: i64 = 1_000_000;

/// Java's last year; its first is as far on the other side.
const LAST_YEAR: i64 = 999_999_999;

/// The fields a text gave.
#[derive(Debug, Clone, Default)]
pub(super) struct Fields {
    pub year: Option<i64>,
    pub month: Option<i64>,
    pub day: Option<i64>,
    pub day_of_year: Option<i64>,
    pub week_year: Option<i64>,
    pub week: Option<i64>,
    pub weekday: Option<i64>,
    pub hour: Option<i64>,
    pub hour_of_half: Option<i64>,
    pub pm: Option<bool>,
    pub minute: Option<i64>,
    pub second: Option<i64>,
    pub nanos: Option<i64>,
    pub zone: Option<Zone>,
    /// Whether a pattern's `Z`, `X` or `x` read the zone.
    pub is_offset: bool,
}

impl Fields {
    /// Where the number of the pattern letter `field` goes.
    pub fn slot(&mut self, field: char) -> Option<&mut Option<i64>> {
        Some(match field {
            'y' | 'u' => &mut self.year,
            'M' => &mut self.month,
            'd' => &mut self.day,
            'D' => &mut self.day_of_year,
            'x' => &mut self.week_year,
            'w' => &mut self.week,
            'e' => &mut self.weekday,
            'H' => &mut self.hour,
            'h' => &mut self.hour_of_half,
            'm' => &mut self.minute,
            's' => &mut self.second,
            _ => return None,
        })
    }

    /// The date the fields give. A missing year is 1970, a missing month or day the first. A missing time is midnight,
    /// or at [`Fill::End`] the last of the day, hour, minute or second; OpenSearch is less strict there.
    pub fn resolve(mut self, style: Style, fill: Fill, weeks: Week) -> Option<Read> {
        if let Fill::Ingest { year, has_zone } = fill {
            if has_zone && self.is_offset {
                self.zone = None;
            }
            self.be_in(year);
        }
        let style = match fill {
            Fill::Start | Fill::Ingest { .. } => style,
            Fill::End => Style::Smart,
        };
        let days = self.days(style, weeks)?;
        let (of_day, nanos) = self.time(style, fill)?;
        // On its own, 24:00 is the first midnight of 1970.
        let dated = self.year.is_some() || self.month.is_some() || self.week_year.is_some();
        let of_day = if dated {
            of_day
        } else {
            of_day % MILLIS_PER_DAY
        };
        let local = days.checked_mul(MILLIS_PER_DAY)?.checked_add(of_day)?;
        let parsed = match self.zone {
            Some(zone) => {
                let instant = zone.to_utc(local);
                Parsed::Offset(instant, local - instant)
            }
            None => Parsed::Local(local),
        };
        Some(Read { parsed, nanos })
    }

    /// Moves a date that names no year, nor a week of a year, to `year`.
    fn be_in(&mut self, year: i64) {
        let of_week = self.week_year.is_some() && self.week.is_some();
        if self.year.is_some() || of_week {
            return;
        }
        let month = self.month.and_then(|month| u32::try_from(month).ok());
        let last = month_length(year, month.unwrap_or(1));
        *self = Self {
            year: Some(year),
            day: self.day.map(|day| match day {
                1..=31 => day.min(last.into()),
                _ => day,
            }),
            day_of_year: None,
            zone: None,
            ..self.clone()
        };
    }

    /// The day, since 1970-01-01.
    fn days(&self, style: Style, weeks: Week) -> Option<i64> {
        if let Some(year) = self.week_year.filter(|_| self.year.is_none()) {
            return week_days(year, self.week, self.weekday, weeks);
        }
        let year = self.year.unwrap_or(1970);
        if year.abs() > LAST_YEAR {
            return None;
        }
        if let (None, None, Some(of_year)) = (self.month, self.day, self.day_of_year) {
            let days = days_from_civil(year, 1, 1) + of_year - 1;
            return ((1..=366).contains(&of_year) && civil_from_days(days).0 == year)
                .then_some(days);
        }
        let (month, day) = (self.month.unwrap_or(1), self.day.unwrap_or(1));
        if style == Style::Lenient {
            let months = year * 12 + month - 1;
            let first = u32::try_from(months.rem_euclid(12)).ok()? + 1;
            return Some(days_from_civil(months.div_euclid(12), first, 1) + day - 1);
        }
        let month = u32::try_from(month)
            .ok()
            .filter(|month| (1..=12).contains(month))?;
        let last = month_length(year, month);
        let day = u32::try_from(day)
            .ok()
            .filter(|day| (1..=31).contains(day))?;
        if day > last && style == Style::Strict {
            return None;
        }
        Some(days_from_civil(year, month, day.min(last)))
    }

    /// The milliseconds since midnight, and the nanoseconds past them.
    fn time(&self, style: Style, fill: Fill) -> Option<(i64, u32)> {
        let hour = match (self.hour, self.hour_of_half, self.pm) {
            (Some(hour), _, _) => Some(hour),
            (None, Some(hour), Some(pm)) if (1..=12).contains(&hour) => {
                Some(hour % 12 + if pm { 12 } else { 0 })
            }
            (None, Some(hour), None) if (1..=12).contains(&hour) => None,
            (None, Some(_), _) => return None,
            (None, None, _) => None,
        };
        // `h` without `a` gives no time of day, as OpenSearch reads it.
        let timed = hour.is_some() || self.hour_of_half.is_none();
        let part = |given: Option<i64>, last: i64| match (given.filter(|_| timed), fill) {
            (Some(given), _) => given,
            (None, Fill::Start | Fill::Ingest { .. }) => 0,
            (None, Fill::End) => last,
        };
        let (hour, minute) = (part(hour, 23), part(self.minute, 59));
        let (second, nanos) = (part(self.second, 59), part(self.nanos, 999_999_999));
        let next_midnight =
            style != Style::Strict && (hour, minute, second, nanos) == (24, 0, 0, 0);
        let of_day =
            (0..24).contains(&hour) && (0..60).contains(&minute) && (0..60).contains(&second);
        if !of_day && !next_midnight {
            return None;
        }
        let millis = ((hour * 60 + minute) * 60 + second) * 1000 + nanos / NANOS_PER_MILLI;
        Some((millis, u32::try_from(nanos % NANOS_PER_MILLI).ok()?))
    }
}

/// The day of one of `weeks`: its first unless `weekday` says otherwise, and that of the first week without `week`.
/// Without `weekday`, week 53 of a year with 52 is the first of the next, as in OpenSearch.
fn week_days(year: i64, week: Option<i64>, weekday: Option<i64>, weeks: Week) -> Option<i64> {
    if year.abs() > LAST_YEAR {
        return None;
    }
    let first = first_week(year, weeks);
    let week = week.unwrap_or(1);
    let last = if weekday.is_some() {
        (first_week(year + 1, weeks) - first) / 7
    } else {
        53
    };
    let day = weekday.unwrap_or(1);
    ((1..=last).contains(&week) && (1..=7).contains(&day)).then(|| first + (week - 1) * 7 + day - 1)
}

/// The first day of the first of `weeks` of `year`: the week with January 4th when a week needs four days to count.
pub(super) fn first_week(year: i64, weeks: Week) -> i64 {
    let counted = days_from_civil(year, 1, 1) + weeks.least - 1;
    counted - (counted + 3 - weeks.starts).rem_euclid(7)
}

/// The year that the week of `days`, a day of `year`, belongs to.
pub(super) fn week_year(days: i64, year: i64, weeks: Week) -> i64 {
    if days >= first_week(year + 1, weeks) {
        year + 1
    } else if days < first_week(year, weeks) {
        year - 1
    } else {
        year
    }
}
