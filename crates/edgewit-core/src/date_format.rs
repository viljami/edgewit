//! Dates in a field's `format` (spec §4: built-in formats joined with `||`), read as epoch milliseconds, as
//! OpenSearch stores them. A format may also be a Java pattern such as `dd/MM/yyyy` (ADR 0008, ADR 0075), read as
//! [`crate::java_time`] reads it, and may start with OpenSearch's legacy `8` prefix.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use serde_json::Value;

use crate::java_time::{Names, Parsed, Pattern, PatternError};

const MILLIS_PER_DAY: i64 = 86_400_000;

/// The built-in date formats Edgewit reads, besides Java patterns (spec §4).
const SUPPORTED_NAMES: [&str; 5] = [
    "strict_date_optional_time",
    "date_optional_time",
    "strict_date_time",
    "epoch_millis",
    "epoch_second",
];

/// Why a `format` was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// OpenSearch refuses it, with this message.
    Invalid(String),
    /// OpenSearch reads it; Edgewit does not.
    Unsupported,
}

/// Checks a `format` as OpenSearch does when a mapping names it: built-in names and Java patterns joined with `||`,
/// optionally after the legacy `8` prefix.
///
/// # Errors
///
/// [`FormatError::Invalid`] with OpenSearch's message, or [`FormatError::Unsupported`] for a built-in name or pattern
/// letter Edgewit does not read.
pub fn check(format: &str) -> Result<(), FormatError> {
    if format.is_empty() {
        return Err(FormatError::Invalid("No date pattern provided".to_owned()));
    }
    let format = format.strip_prefix('8').unwrap_or(format);
    for part in format.split("||") {
        if part.is_empty() {
            return Err(FormatError::Invalid(format!(
                "Cannot have empty element in multi date format pattern: {format}"
            )));
        }
        if SUPPORTED_NAMES.contains(&part) {
            continue;
        }
        if names::is_built_in(part) {
            return Err(FormatError::Unsupported);
        }
        Pattern::compile(part, Names::Root).map_err(|error| match error {
            PatternError::Invalid(reason) => {
                FormatError::Invalid(format!("Invalid format: [{part}]: {reason}"))
            }
            PatternError::Unsupported => FormatError::Unsupported,
        })?;
    }
    Ok(())
}

/// Which end of a partial date fills its missing parts: the start (`2026-01-02` is 00:00) or, for the upper bound of
/// `lte` and `gt`, the last millisecond (23:59:59.999). A missing month or day is the first at both ends, as in
/// OpenSearch: `2026` ends with January 1st.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Start,
    End,
}

/// Whether `value` parses with any of the `||`-separated formats in `format`. A JSON number is read as its text, as
/// OpenSearch does.
#[must_use]
pub fn parses(format: &str, value: &Value) -> bool {
    millis(format, value).is_some()
}

/// `value` in epoch milliseconds, from the first format in `format` that parses it.
#[must_use]
pub fn millis(format: &str, value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => parse(format, text, Fill::Start),
        Value::Number(number) => parse(format, &number.to_string(), Fill::Start),
        _ => None,
    }
}

/// `text` in epoch milliseconds, from the first format in `format` that parses it, missing parts filled as `fill`
/// asks.
#[must_use]
pub fn parse(format: &str, text: &str, fill: Fill) -> Option<i64> {
    read(format, text, fill).map(Parsed::utc)
}

/// As [`parse`], telling a time whose offset the text gives from a local one. Epoch milliseconds and seconds are local
/// times too: OpenSearch moves them into a query's `time_zone`.
#[must_use]
pub fn read(format: &str, text: &str, fill: Fill) -> Option<Parsed> {
    let format = format.strip_prefix('8').unwrap_or(format);
    format
        .split("||")
        .find_map(|name| parse_as(name, text, fill))
}

fn parse_as(format: &str, text: &str, fill: Fill) -> Option<Parsed> {
    match format {
        "strict_date_optional_time" | "date_optional_time" => date_optional_time(text, fill),
        "strict_date_time" => strict_date_time(text),
        "epoch_millis" => epoch(text, 1).map(Parsed::Local),
        "epoch_second" => epoch(text, 1000).map(Parsed::Local),
        pattern => self::pattern(pattern, text, fill),
    }
}

/// An optional `-`, digits, and an optional fraction, in units of `unit` milliseconds.
fn epoch(text: &str, unit: i64) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    if !all_digits(whole, 1..=19) || !all_digits(fraction, 1..=9) {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction = format!("{fraction:0<9}")[..9].parse::<i64>().ok()?;
    let millis = whole.checked_mul(unit)? + fraction * unit / 1_000_000_000;
    Some(if negative { -millis } else { millis })
}

/// `yyyy[-MM[-dd]]`, then optionally `T` and a time with an optional zone.
fn date_optional_time(text: &str, fill: Fill) -> Option<Parsed> {
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    let mut parts = date.split('-');
    let year = number(parts.next()?, 4)?;
    let month = parts.next().map(|month| number(month, 2));
    let day = parts.next().map(|day| number(day, 2));
    if parts.next().is_some() {
        return None;
    }
    let (month, day, last) = match (month, day) {
        (None, None) => (1, 1, Unit::Year),
        (Some(Some(month)), None) if (1..=12).contains(&month) => (month, 1, Unit::Month),
        (Some(Some(month)), Some(Some(day))) if valid_day(year, month, day) => {
            (month, day, Unit::Day)
        }
        _ => return None,
    };
    let start = days_from_civil(i64::from(year), month, day) * MILLIS_PER_DAY;
    if !text.contains('T') {
        return Some(Parsed::Local(filled(start, last, fill)));
    }
    if last != Unit::Day {
        return None;
    }
    let (in_day, offset, unit) = time_with_zone(time, false)?;
    let local = filled(start + in_day, unit, fill);
    Some(offset.map_or(Parsed::Local(local), |offset| {
        Parsed::Offset(local - offset, offset)
    }))
}

/// `yyyy-MM-ddTHH:mm:ss.SSS` and a zone.
fn strict_date_time(text: &str) -> Option<Parsed> {
    let (date, time) = text.split_once('T')?;
    if date.len() != 10 {
        return None;
    }
    let day = date_optional_time(date, Fill::Start)?.utc();
    let (in_day, offset, _) = time_with_zone(time, true)?;
    let offset = offset?;
    Some(Parsed::Offset(day + in_day - offset, offset))
}

/// The smallest part a date gives, which a partial date's [`Fill::End`] completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
    Milli,
}

/// `start` or, for [`Fill::End`], the last millisecond of the `unit` that starts there; of a year or a month, of its
/// first day.
fn filled(start: i64, unit: Unit, fill: Fill) -> i64 {
    if fill == Fill::Start {
        return start;
    }
    let length = match unit {
        Unit::Year | Unit::Month | Unit::Day => MILLIS_PER_DAY,
        Unit::Hour => 3_600_000,
        Unit::Minute => 60_000,
        Unit::Second => 1000,
        Unit::Milli => 1,
    };
    start + length - 1
}

/// `HH[:mm[:ss[.fraction]]]` and an optional zone (`Z`, `±HH`, `±HHmm` or `±HH:mm`): the milliseconds after local
/// midnight, the zone's offset, and the smallest part given. `full` asks for every part and the zone.
fn time_with_zone(text: &str, full: bool) -> Option<(i64, Option<i64>, Unit)> {
    let zone_at = text.find(['Z', '+', '-']).unwrap_or(text.len());
    let (time, zone) = text.split_at(zone_at);
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    let fields: Vec<Option<u32>> = clock.split(':').map(|part| number(part, 2)).collect();
    let limits = [23, 59, 59];
    if fields.len() > 3
        || !fields
            .iter()
            .zip(limits)
            .all(|(field, limit)| field.is_some_and(|value| value <= limit))
    {
        return None;
    }
    if fraction.is_some_and(|digits| fields.len() != 3 || !all_digits(digits, 1..=9)) {
        return None;
    }
    if full && (fields.len() != 3 || fraction.is_none() || zone.is_empty()) {
        return None;
    }
    let part = |index: usize| i64::from(fields.get(index).copied().flatten().unwrap_or(0));
    let millis = fraction.map_or(0, |digits| {
        format!("{digits:0<3}")[..3].parse::<i64>().unwrap_or(0)
    });
    let unit = match (fields.len(), fraction) {
        (_, Some(_)) => Unit::Milli,
        (1, None) => Unit::Hour,
        (2, None) => Unit::Minute,
        _ => Unit::Second,
    };
    let local = ((part(0) * 60 + part(1)) * 60 + part(2)) * 1000 + millis;
    let offset = if zone.is_empty() {
        None
    } else {
        Some(zone_offset(zone)?)
    };
    Some((local, offset, unit))
}

/// The zone's offset from UTC in milliseconds.
fn zone_offset(zone: &str) -> Option<i64> {
    if zone == "Z" {
        return Some(0);
    }
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let offset = zone.strip_prefix(['+', '-'])?;
    let (hours, minutes) = match offset.len() {
        2 => (offset, "00"),
        4 => offset.split_at(2),
        5 => offset.split_once(':')?,
        _ => return None,
    };
    let hours = number(hours, 2).filter(|hours| *hours <= 18)?;
    let minutes = number(minutes, 2).filter(|minutes| *minutes <= 59)?;
    Some(sign * i64::from(hours * 60 + minutes) * 60_000)
}

/// `text` read with a Java pattern ([`crate::java_time`]).
fn pattern(pattern: &str, text: &str, fill: Fill) -> Option<Parsed> {
    let (parsed, unit) = Pattern::compile(pattern, Names::Root).ok()?.read(text)?;
    Some(match parsed {
        Parsed::Offset(at, offset) => Parsed::Offset(filled(at, unit, fill), offset),
        Parsed::Instant(at) | Parsed::Local(at) => Parsed::Local(filled(at, unit, fill)),
    })
}

pub(crate) fn valid_day(year: u32, month: u32, day: u32) -> bool {
    (1..=12).contains(&month) && (1..=days_in_month(i64::from(year), month)).contains(&day)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date of a day since 1970-01-01: year, month (1–12), day (1–31).
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = u32::try_from(day_of_year - (153 * shifted + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    })
    .unwrap_or(1);
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The days in `month` of `year`.
pub(crate) fn month_length(year: i64, month: u32) -> u32 {
    days_in_month(year, month)
}

/// `text` as a number when it is exactly `width` ASCII digits.
fn number(text: &str, width: usize) -> Option<u32> {
    all_digits(text, width..=width)
        .then(|| text.parse().ok())
        .flatten()
}

fn all_digits(text: &str, len: std::ops::RangeInclusive<usize>) -> bool {
    len.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

mod names;

#[cfg(test)]
mod tests;
