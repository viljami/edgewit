//! The times of `earliest` and `latest` in a PPL search (ADR 0485), as date math of a search: `-1d@d`, a day ago at the start of
//! that day, is `now-1d/d`. A quarter and a day of the week are counted here, since date math has neither.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/search/#time-modifiers>

use std::fmt::Write as _;

use jiff::{Span, Timestamp, civil::DateTime, tz::TimeZone};

/// Units by their names: that of date math, or `q` for a quarter.
const UNITS: &[(char, &[&str])] = &[
    ('s', &["s", "sec", "secs", "second", "seconds"]),
    ('m', &["m", "min", "mins", "minute", "minutes"]),
    ('h', &["h", "hr", "hrs", "hour", "hours"]),
    ('d', &["d", "day", "days"]),
    ('w', &["w", "wk", "wks", "week", "weeks"]),
    ('M', &["mon", "month", "months"]),
    ('q', &["q", "qtr", "qtrs", "quarter", "quarters"]),
    ('y', &["y", "yr", "yrs", "year", "years"]),
];

/// The time that the unquoted `text` means at `now`, in milliseconds: a number is in seconds.
///
/// # Errors
///
/// Why it is no time.
pub fn unquoted(text: &str, now: i64) -> Result<String, String> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let is_number = !whole.is_empty() && digits(whole.trim_start_matches('-')) && digits(part);
    if !is_number || whole == "-" {
        return read(text, now);
    }
    // Three digits after the point are milliseconds.
    let part = format!("{part:0<3}");
    let millis = format!("{whole}{}", &part[..3]).parse::<i64>();
    let millis = millis.map_err(|_| format!("[{text}] is too large for a time"))?;
    Ok(millis.to_string())
}

/// The time that `text` means at `now`, in milliseconds.
///
/// # Errors
///
/// Why it is no time.
pub fn read(text: &str, now: i64) -> Result<String, String> {
    if ["now", "now()"]
        .iter()
        .any(|word| text.eq_ignore_ascii_case(word))
    {
        return Ok("now".to_owned());
    }
    if let Some(at) = american(text) {
        return Ok(at.to_string());
    }
    // A date in any other form is for the field to read.
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(text.replacen(' ', "T", 1));
    }
    if !text.starts_with(['+', '-', '@']) {
        return Err(format!(
            "[{text}] is no time: expected one such as [-1d@d], [now] or [2026-01-31 12:00:00]"
        ));
    }
    let too_far = || format!("The time [{text}] is too far away");
    let now = Timestamp::from_millisecond(now).map_err(|_| too_far())?;
    let mut now = TimeZone::UTC.to_datetime(now);
    let mut out = "now".to_owned();
    let mut rest = text;
    while let Some(sign) = rest.chars().next() {
        rest = &rest[sign.len_utf8()..];
        let is_digit = |c: char| c.is_ascii_digit();
        if sign == '@' {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
            let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
            snap(name, now, &mut out)?;
            rest = after;
            continue;
        }
        if !matches!(sign, '+' | '-') {
            return Err(format!(
                "Unexpected character '{sign}' in the time [{text}]"
            ));
        }
        let (count, after) = rest.split_at(rest.find(|c| !is_digit(c)).unwrap_or(rest.len()));
        let end = after.find(|c: char| !c.is_ascii_alphabetic());
        let (name, after) = after.split_at(end.unwrap_or(after.len()));
        let count = if count.is_empty() { "1" } else { count };
        let count: i32 = count.parse().map_err(|_| too_far())?;
        let (count, unit) = match unit(name)? {
            'q' => (count.checked_mul(3).ok_or_else(too_far)?, 'M'),
            unit => (count, unit),
        };
        now = moved(now, if sign == '-' { -count } else { count }, unit).ok_or_else(too_far)?;
        _ = write!(out, "{sign}{count}{unit}");
        rest = after;
    }
    Ok(out)
}

/// `01/31/2026:12:00:00`.
fn american(text: &str) -> Option<DateTime> {
    DateTime::strptime("%m/%d/%Y:%H:%M:%S", text).ok()
}

fn unit(name: &str) -> Result<char, String> {
    let lower = name.to_ascii_lowercase();
    let known = UNITS.iter().find(|(_, names)| names.contains(&&*lower));
    known
        .map(|(unit, _)| *unit)
        .ok_or_else(|| format!("Unsupported unit alias: {name}"))
}

fn moved(now: DateTime, count: i32, unit: char) -> Option<DateTime> {
    let span = Span::new();
    let span = match unit {
        's' => span.try_seconds(count),
        'm' => span.try_minutes(count),
        'h' => span.try_hours(count),
        'd' => span.try_days(count),
        'w' => span.try_weeks(count),
        'M' => span.try_months(count),
        _ => span.try_years(count),
    };
    now.checked_add(span.ok()?).ok()
}

/// Goes back from `now` to the start of the unit that is called `name`, in `out`.
fn snap(name: &str, now: DateTime, out: &mut String) -> Result<(), String> {
    let day = match name.to_ascii_lowercase().as_bytes() {
        [b'w', day @ b'0'..=b'7'] => Some(i32::from(day - b'0') % 7),
        _ => None,
    };
    let unit = if day.is_some() { 'w' } else { unit(name)? };
    match unit {
        // A week begins on Sunday here, and on Monday in date math.
        'w' => {
            let today = i32::from(now.weekday().to_monday_zero_offset());
            let day = (day.unwrap_or(0) + 6) % 7;
            let days = if day > today { day - 7 } else { day };
            out.push_str("/w");
            match days {
                0 => (),
                days => _ = write!(out, "{days:+}d"),
            }
        }
        'q' => {
            out.push_str("/M");
            match (now.month() - 1) % 3 {
                0 => (),
                months => _ = write!(out, "-{months}M"),
            }
        }
        unit => {
            out.push('/');
            out.push(unit);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
