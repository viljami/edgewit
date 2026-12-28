//! `strftime`: a time by the letters of C, each as OpenSearch's plugin writes it.

use std::fmt::Write as _;

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use num_traits::AsPrimitive;

use crate::sql::expression::{moment::epoch_seconds, value::Val};

/// The last second of the year 3001 that is shown, and before 1970 as many.
const FARTHEST: i64 = 32_536_771_199;

/// What a number is from on where it is of milliseconds.
const MILLIS: f64 = 1e11;

/// The specifiers that mean the same to `jiff`.
const SAME: &[&str] = &[
    "%H", "%I", "%M", "%p", "%S", "%T", "%F", "%a", "%d", "%j", "%V", "%b", "%m", "%G", "%g", "%y",
    "%Y", "%k", "%e", "%w",
];

/// The seconds since 1970 of a number or a time, with a fraction.
pub fn seconds(value: &Val) -> Option<f64> {
    let seconds = match value {
        Val::Stamp(stamp) => epoch_seconds(*stamp),
        value => {
            let number = value.number()?;
            if number.abs() >= MILLIS {
                number / 1000.0
            } else {
                number
            }
        }
    };
    let whole: i64 = seconds.as_();
    (-FARTHEST..=FARTHEST).contains(&whole).then_some(seconds)
}

/// The time `seconds` after 1970, UTC, by `format`.
pub fn shown(seconds: f64, format: &str) -> Option<String> {
    let whole: i64 = seconds.as_();
    let nanos: i32 = ((seconds - AsPrimitive::<f64>::as_(whole)) * 1e9).as_();
    let time = Timestamp::new(whole, nanos).ok()?;
    let civil = TimeZone::UTC.to_datetime(time);
    // The parts are replaced one after another, as the plugin does it.
    let mut out = subseconds(format, civil).replace("%%", MARK);
    for (name, text) in [
        ("%c", civil.strftime("%a %b %d %H:%M:%S %Y").to_string()),
        ("%+", civil.strftime("%a %b %d %H:%M:%S UTC %Y").to_string()),
        ("%Ez", "+0".to_owned()),
        ("%f", format!("{:06}", civil.subsec_nanosecond() / 1000)),
        ("%s", time.as_second().to_string()),
        ("%X", civil.strftime("%T").to_string()),
        ("%Z", "UTC".to_owned()),
        ("%z", "+0000".to_owned()),
        ("%:z", "+00:00".to_owned()),
        ("%::z", format!("+00:00:{:02}", civil.second())),
        ("%:::z", "+00".to_owned()),
        ("%x", civil.strftime("%m/%d/%Y").to_string()),
        ("%U", format!("{:02}", week_from_sunday(civil))),
        // The plugin has no locale, whose names are the short ones.
        ("%A", civil.strftime("%a").to_string()),
        ("%B", civil.strftime("%b").to_string()),
        ("%C", format!("{:02}", civil.year() / 100)),
    ] {
        out = out.replace(name, &text);
    }
    for name in SAME {
        if out.contains(name) {
            out = out.replace(name, &civil.strftime(name).to_string());
        }
    }
    Some(out.replace(MARK, "%"))
}

/// What stands for `%%` meanwhile.
const MARK: &str = "\u{1}PERCENT\u{1}";

/// The number of the week `time` is in, the one with 1 January being 0 and each starting on a Sunday.
fn week_from_sunday(time: DateTime) -> i16 {
    let first = time
        .date()
        .first_of_year()
        .weekday()
        .to_sunday_zero_offset();
    (time.day_of_year() - 1 + i16::from(first)) / 7
}

/// `format` with its fractions of a second: `%3N` cut to as many digits, `%Q` in thousandths, `%6Q` and `%9Q`.
fn subseconds(format: &str, time: DateTime) -> String {
    let nanos = time.subsec_nanosecond();
    let mut out = String::new();
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let digit = rest[1..]
            .chars()
            .next()
            .and_then(|digit| digit.to_digit(10));
        let after = 1 + usize::from(digit.is_some());
        match rest[after..].chars().next() {
            Some('N') => {
                let places = digit.unwrap_or(9);
                let part = f64::from(nanos) / 1e9 * 10_f64.powi(places.as_());
                let part: i64 = part.as_();
                let width: usize = places.as_();
                let _ = write!(out, "{part:0width$}");
            }
            Some('Q') => {
                let _ = match digit {
                    Some(6) => write!(out, "{:06}", nanos / 1000),
                    Some(9) => write!(out, "{nanos:09}"),
                    _ => write!(out, "{:03}", nanos / 1_000_000),
                };
            }
            _ => {
                out.push('%');
                rest = &rest[1..];
                continue;
            }
        }
        rest = &rest[after + 1..];
    }
    out + rest
}

#[cfg(test)]
mod tests;
