//! Epoch milliseconds as text in a date `format`, as aggregations show dates (`key_as_string`, `value_as_string`).
//! The first of `||`-separated formats renders; built-in ISO formats render as `2026-01-02T03:04:05.006Z`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use crate::{
    date_format::{named, snake, split_locale},
    java_time::{Locale, Pattern},
    moment::Moment,
};

/// `millis` in the first format of `format`.
#[must_use]
pub fn render(format: &str, millis: i64) -> String {
    render_at(format, millis, 0)
}

/// `millis` in the first format of `format` as local time `offset` milliseconds from UTC: the built-in formats with a
/// zone end in the offset (`+02:00`), or `Z` for none.
#[must_use]
pub fn render_at(format: &str, millis: i64, offset: i64) -> String {
    render_moment(format, Moment::at(millis), offset)
}

/// As [`render_at`], to the nanosecond where the format goes that far.
#[must_use]
pub fn render_moment(format: &str, moment: Moment, offset: i64) -> String {
    let Moment { millis, nanos } = moment;
    let (tag, format) = split_locale(format);
    let format = format.strip_prefix('8').unwrap_or(format);
    let first = format.split("||").next().unwrap_or_default();
    match first {
        "epoch_micros" => with_fraction(
            i128::from(millis) * 1000 + i128::from(nanos / 1000),
            &format!("{:03}", nanos % 1000),
        ),
        "epoch_millis" => with_fraction(millis.into(), &format!("{nanos:06}")),
        "epoch_second" => with_fraction(
            millis.div_euclid(1000).into(),
            &format!("{:03}{nanos:06}", millis.rem_euclid(1000)),
        ),
        name => match named(&snake(name)) {
            Some(named) => named.write.write(moment, offset),
            None => pattern(name, Locale::of(tag), moment, offset),
        },
    }
}

/// `whole`, with the digits of its `fraction` unless all are 0.
fn with_fraction(whole: i128, fraction: &str) -> String {
    match fraction.trim_end_matches('0') {
        "" => whole.to_string(),
        digits => format!("{whole}.{digits}"),
    }
}

/// `moment` as local time `offset` milliseconds from UTC in a Java pattern ([`crate::java_time`]); in the ISO
/// format when the pattern is not one Edgewit reads.
fn pattern(pattern: &str, locale: Locale, moment: Moment, offset: i64) -> String {
    let iso = "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'";
    Pattern::compile(pattern, locale)
        .or_else(|_| Pattern::compile(iso, Locale::ROOT))
        .map(|pattern| pattern.write(moment, offset))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
