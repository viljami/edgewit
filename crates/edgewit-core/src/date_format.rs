//! Whether a document value is a date in a field's `format` (spec §4: built-in formats joined with `||`).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use serde_json::Value;

/// Whether `value` parses with any of the `||`-separated formats in `format`. A JSON number is read as its text, as
/// OpenSearch does.
#[must_use]
pub fn parses(format: &str, value: &Value) -> bool {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return false,
    };
    format.split("||").any(|name| parses_as(name, &text))
}

fn parses_as(format: &str, text: &str) -> bool {
    match format {
        "strict_date_optional_time" | "date_optional_time" => date_optional_time(text),
        "strict_date_time" => strict_date_time(text),
        "epoch_millis" | "epoch_second" => epoch(text),
        _ => false,
    }
}

/// An optional `-`, digits, and an optional fraction.
fn epoch(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    all_digits(whole, 1..=19) && all_digits(fraction, 1..=9)
}

/// `yyyy[-MM[-dd]]`, then optionally `T` and a time with an optional zone.
fn date_optional_time(text: &str) -> bool {
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    let mut parts = date.split('-');
    let Some(year) = parts.next().and_then(|year| number(year, 4)) else {
        return false;
    };
    let month = parts.next().map(|month| number(month, 2));
    let day = parts.next().map(|day| number(day, 2));
    if parts.next().is_some() {
        return false;
    }
    let valid_date = match (month, day) {
        (None, None) => true,
        (Some(Some(month)), None) => (1..=12).contains(&month),
        (Some(Some(month)), Some(Some(day))) => valid_day(year, month, day),
        _ => false,
    };
    let full_date = day.is_some();
    valid_date && (!text.contains('T') || (full_date && time_with_zone(time, false)))
}

/// `yyyy-MM-ddTHH:mm:ss.SSS` and a zone.
fn strict_date_time(text: &str) -> bool {
    let Some((date, time)) = text.split_once('T') else {
        return false;
    };
    date.len() == 10 && date_optional_time(date) && time_with_zone(time, true)
}

/// `HH[:mm[:ss[.fraction]]]` and an optional zone (`Z`, `±HH`, `±HHmm` or `±HH:mm`). `full` asks for every part
/// and the zone.
fn time_with_zone(text: &str, full: bool) -> bool {
    let zone_at = text.find(['Z', '+', '-']).unwrap_or(text.len());
    let (time, zone) = text.split_at(zone_at);
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    let fields: Vec<Option<u32>> = clock.split(':').map(|part| number(part, 2)).collect();
    let limits = [23, 59, 59];
    let clock_ok = fields.len() <= 3
        && fields
            .iter()
            .zip(limits)
            .all(|(field, limit)| field.is_some_and(|value| value <= limit));
    let fraction_ok = fraction.is_none_or(|digits| fields.len() == 3 && all_digits(digits, 1..=9));
    let complete = fields.len() == 3 && fraction.is_some() && !zone.is_empty();
    clock_ok && fraction_ok && zone_ok(zone) && (!full || complete)
}

fn zone_ok(zone: &str) -> bool {
    if zone.is_empty() || zone == "Z" {
        return true;
    }
    let Some(offset) = zone.strip_prefix(['+', '-']) else {
        return false;
    };
    let (hours, minutes) = match offset.len() {
        2 => (offset, "00"),
        4 => offset.split_at(2),
        5 => match offset.split_once(':') {
            Some(pair) => pair,
            None => return false,
        },
        _ => return false,
    };
    number(hours, 2).is_some_and(|hours| hours <= 18)
        && number(minutes, 2).is_some_and(|minutes| minutes <= 59)
}

fn valid_day(year: u32, month: u32, day: u32) -> bool {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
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

#[cfg(test)]
mod tests;
