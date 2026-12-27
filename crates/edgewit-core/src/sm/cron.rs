//! Unix cron expressions, as OpenSearch's job scheduler reads them for snapshot management schedules (ADR 0072):
//! five fields (minute, hour, day of month, month, day of week) of `*`, numbers, ranges, steps and lists, with month
//! (`JAN`) and day (`MON`) names; Sunday is `0` or `7`. When both day fields are restricted, a day matching either
//! runs, as in Vixie cron.

pub mod times;

use jiff::{
    ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

/// How far ahead the next run is looked for: past it, an expression never runs (`0 0 30 2 *`).
const HORIZON_DAYS: u32 = 366 * 5;

/// A parsed expression: the values each field allows, as bit sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    any_day: bool,
    any_weekday: bool,
}

impl Cron {
    /// Parses `expression`.
    ///
    /// # Errors
    ///
    /// Why the expression is no Unix cron expression.
    pub fn parse(expression: &str) -> Result<Self, String> {
        let fields: Vec<&str> = expression.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(format!(
                "Invalid cron expression [{expression}]: expected 5 fields, found {}",
                fields.len()
            ));
        };
        let wrap = |why: String| format!("Invalid cron expression [{expression}]: {why}");
        let mut weekdays = field(weekday, 0, 7, &DAYS).map_err(wrap)?;
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays | 1) & !(1 << 7);
        }
        Ok(Self {
            minutes: field(minute, 0, 59, &[]).map_err(wrap)?,
            hours: field(hour, 0, 23, &[]).map_err(wrap)?,
            days: field(day, 1, 31, &[]).map_err(wrap)?,
            months: field(month, 1, 12, &MONTHS).map_err(wrap)?,
            weekdays,
            any_day: day == "*" || day == "?",
            any_weekday: weekday == "*" || weekday == "?",
        })
    }

    /// The first time after `after_ms` (epoch milliseconds) that the expression names in `zone`; `None` when there is
    /// none in the next five years.
    #[must_use]
    pub fn next_after(&self, after_ms: i64, zone: &TimeZone) -> Option<i64> {
        let after = jiff::Timestamp::from_millisecond(after_ms).ok()?;
        let mut date = zone.to_datetime(after).date();
        for _ in 0..HORIZON_DAYS {
            if self.runs_on(date) {
                for hour in (0..24).filter(|hour| self.hours & (1 << hour) != 0) {
                    for minute in (0..60).filter(|minute| self.minutes & (1 << minute) != 0) {
                        let local = DateTime::new(
                            date.year(),
                            date.month(),
                            date.day(),
                            hour,
                            minute,
                            0,
                            0,
                        )
                        .ok()?;
                        let at = zone.to_ambiguous_timestamp(local).compatible().ok()?;
                        if at > after {
                            return Some(at.as_millisecond());
                        }
                    }
                }
            }
            date = date.checked_add(1.day()).ok()?;
        }
        None
    }

    fn runs_on(&self, date: Date) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().to_sunday_zero_offset()) != 0;
        match (self.any_day, self.any_weekday) {
            (true, true) => true,
            (true, false) => weekday,
            (false, true) => day,
            (false, false) => day || weekday,
        }
    }
}

/// The values a field allows, between `min` and `max`, as a bit set.
fn field(text: &str, min: u32, max: u32, names: &[&str]) -> Result<u64, String> {
    let mut set = 0;
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((range, step)) => (
                range,
                step.parse::<u32>()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or_else(|| format!("invalid step [{step}]"))?,
            ),
            None => (item, 1),
        };
        let (low, high) = match range {
            "*" | "?" => (min, max),
            _ => match range.split_once('-') {
                Some((low, high)) => (value(low, min, names)?, value(high, min, names)?),
                None if item.contains('/') => (value(range, min, names)?, max),
                None => {
                    let single = value(range, min, names)?;
                    (single, single)
                }
            },
        };
        if low < min || high > max || low > high {
            return Err(format!("[{range}] is not within {min}-{max}"));
        }
        for value in (low..=high).step_by(step as usize) {
            set |= 1 << value;
        }
    }
    Ok(set)
}

/// A number, or a name counted from `first`.
fn value(text: &str, first: u32, names: &[&str]) -> Result<u32, String> {
    if let Ok(number) = text.parse() {
        return Ok(number);
    }
    names
        .iter()
        .position(|name| name.eq_ignore_ascii_case(text))
        .and_then(|at| u32::try_from(at).ok())
        .map(|at| at + first)
        .ok_or_else(|| format!("invalid value [{text}]"))
}

#[cfg(test)]
mod tests;
