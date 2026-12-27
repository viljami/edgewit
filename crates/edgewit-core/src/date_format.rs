//! Dates in a field's `format` (spec §4: built-in formats joined with `||`), read as epoch milliseconds, as
//! OpenSearch stores them. A format may also be a Java pattern such as `dd/MM/yyyy` (ADR 0008, ADR 0075), read as
//! [`crate::java_time`] reads it, and may start with OpenSearch's legacy `8` prefix.
//!
//! A field's `locale` goes with its `format` everywhere: `{fr}d MMMM yyyy` reads `2 mai 2024`. No Java pattern has a
//! `{`, so no `format` of a user starts so.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use std::borrow::Cow;

use serde_json::Value;

use crate::{
    error::{ErrorKind, IndexError},
    java_time::{Locale, Parsed, Pattern, PatternError, Read},
    moment::Moment,
};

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
        if epoch_unit(part).is_some() || named(&snake(part)).is_some() {
            continue;
        }
        Pattern::compile(part, Locale::ROOT).map_err(|error| match error {
            PatternError::Invalid(reason) => {
                FormatError::Invalid(format!("Invalid format: [{part}]: {reason}"))
            }
            PatternError::Unsupported => FormatError::Unsupported,
        })?;
    }
    Ok(())
}

/// Checks a `format` that a search gives.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one that is not valid, and one that names Edgewit for one that it does not read.
pub fn check_given(format: &str) -> Result<(), IndexError> {
    check(format).map_err(|error| match error {
        FormatError::Invalid(reason) => {
            let cause = reason.starts_with("Invalid format: ").then(|| {
                let (_, cause) = reason.rsplit_once("]: ").unwrap_or_default();
                IndexError::illegal_argument(cause)
            });
            let error = IndexError::illegal_argument(reason);
            match cause {
                Some(cause) => error.with_caused_by(cause),
                None => error,
            }
        }
        FormatError::Unsupported => IndexError::illegal_argument(format!(
            "date format [{format}] is not supported by Edgewit"
        )),
    })
}

/// OpenSearch's error for a `text` that is no date in `format`.
///
/// Java says at which character a `format` of one pattern stops, which Edgewit leaves out.
#[must_use]
pub fn unreadable(text: &str, format: &str) -> IndexError {
    if text.is_empty() {
        return IndexError::illegal_argument("cannot parse empty date");
    }
    let (_, format) = split_locale(format);
    let error = IndexError::illegal_argument(format!(
        "failed to parse date field [{text}] with format [{format}]"
    ));
    if !format.contains("||") && epoch_unit(format).is_none() {
        return error;
    }
    let why = "Failed to parse with all enclosed parsers";
    error.with_caused_by(IndexError::of(ErrorKind::DateTimeParseException, why))
}

/// `format` with the names of the locale `tag`, as [`crate::java_time::tag`] shows it.
#[must_use]
pub fn with_locale(format: &str, tag: &str) -> String {
    format!("{{{tag}}}{format}")
}

/// The locale's tag that [`with_locale`] gave `format`, empty for the root, and the format without it.
#[must_use]
pub fn split_locale(format: &str) -> (&str, &str) {
    format
        .strip_prefix('{')
        .and_then(|rest| rest.split_once('}'))
        .unwrap_or(("", format))
}

/// The `given` format of a request for a field of the format `own`, in the field's locale; `own` when none is given.
#[must_use]
pub fn for_field<'a>(given: Option<&'a str>, own: &'a str) -> Cow<'a, str> {
    match (given, split_locale(own).0) {
        (None, _) => own.into(),
        (Some(given), "") => given.into(),
        (Some(given), tag) => with_locale(given, tag).into(),
    }
}

/// Which end of a partial date fills its missing parts: the start (`2026-01-02` is 00:00) or, for the upper bound of
/// `lte` and `gt`, the last millisecond (23:59:59.999). A missing month or day is the first at both ends, as in
/// OpenSearch: `2026` ends with January 1st.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Start,
    End,
    /// As `Start`, for the ingest processors: a date without a year is one of `year`, the days past the end of its month
    /// are the last, and its offset counts for nothing. In a processor with a time zone, no offset that a Java pattern
    /// reads counts.
    Ingest {
        year: i64,
        has_zone: bool,
    },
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

/// `value` to the nanosecond, from the first format in `format` that parses it.
#[must_use]
pub fn moment(format: &str, value: &Value) -> Option<Moment> {
    let read = match value {
        Value::String(text) => read_exactly(format, text, Fill::Start),
        Value::Number(number) => read_exactly(format, &number.to_string(), Fill::Start),
        _ => None,
    }?;
    Some(Moment {
        millis: read.parsed.utc(),
        nanos: read.nanos,
    })
}

/// As [`parse`], telling a time whose offset the text gives from a local one. Epoch milliseconds and seconds are local
/// times too: OpenSearch moves them into a query's `time_zone`.
#[must_use]
pub fn read(format: &str, text: &str, fill: Fill) -> Option<Parsed> {
    read_exactly(format, text, fill).map(|read| read.parsed)
}

/// As [`read`], to the nanosecond.
pub(crate) fn read_exactly(format: &str, text: &str, fill: Fill) -> Option<Read> {
    let (tag, format) = split_locale(format);
    let format = format.strip_prefix('8').unwrap_or(format);
    format
        .split("||")
        .find_map(|name| read_as(name, text, fill, tag))
}

fn read_as(format: &str, text: &str, fill: Fill, tag: &str) -> Option<Read> {
    if let Some(named) = named(format) {
        return named.read.read(text, fill);
    }
    if let Some(unit) = epoch_unit(format) {
        return epoch(text, unit, fill);
    }
    match named(&snake(format)) {
        Some(named) => named.read.read(text, fill),
        None => Pattern::compile(format, Locale::of(tag))
            .ok()?
            .read(text, fill),
    }
}

/// The nanoseconds in what a format of an epoch counts.
pub(crate) fn epoch_unit(name: &str) -> Option<i64> {
    match name {
        "epoch_second" => Some(1_000_000_000),
        "epoch_millis" => Some(1_000_000),
        "epoch_micros" => Some(1000),
        _ => None,
    }
}

/// An optional `-`, digits, and an optional fraction, in units of `unit` nanoseconds. The fraction of a negative second
/// counts forward, as in OpenSearch: `-1.5` is half a second before 1970.
fn epoch(text: &str, unit: i64, fill: Fill) -> Option<Read> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let places = unit.ilog10() as usize;
    if !all_digits(whole, 1..=19) || !all_digits(fraction, 0..=places) {
        return None;
    }
    let whole = i128::from(whole.parse::<i64>().ok()?) * i128::from(unit);
    let part: i128 = match (fraction, fill) {
        ("", Fill::Start | Fill::Ingest { .. }) => 0,
        ("", Fill::End) => i128::from(unit) - 1,
        (fraction, _) => format!("{fraction:0<places$}").parse().ok()?,
    };
    let nanos = match (negative, places) {
        (false, _) => whole + part,
        (true, 9) => part - whole,
        (true, _) => -whole - part,
    };
    let millis = i64::try_from(nanos.div_euclid(1_000_000)).ok()?;
    Some(Read {
        parsed: match fill {
            Fill::Ingest { .. } => Parsed::Instant(millis),
            Fill::Start | Fill::End => Parsed::Local(millis),
        },
        nanos: u32::try_from(nanos.rem_euclid(1_000_000)).ok()?,
    })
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

fn all_digits(text: &str, len: std::ops::RangeInclusive<usize>) -> bool {
    len.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

mod named;
mod table;

pub(crate) use named::{named, snake};

#[cfg(test)]
mod tests;
