//! Epoch milliseconds as text in a date `format`, as aggregations show dates (`key_as_string`, `value_as_string`).
//! The first of `||`-separated formats renders; built-in ISO formats render as `2026-01-02T03:04:05.006Z`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use std::fmt::Write;

use crate::java_time::{Names, Pattern};

/// `millis` in the first format of `format`.
#[must_use]
pub fn render(format: &str, millis: i64) -> String {
    let first = format.split("||").next().unwrap_or_default();
    match first {
        "epoch_millis" => millis.to_string(),
        "epoch_second" => millis.div_euclid(1000).to_string(),
        "strict_date_optional_time"
        | "date_optional_time"
        | "strict_date_optional_time_nanos"
        | "strict_date_time"
        | "date_time" => pattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", millis, 0),
        pattern_text => pattern(pattern_text, millis, 0),
    }
}

/// `millis` in the first format of `format` as local time `offset` milliseconds from UTC: the built-in ISO formats
/// end in the offset (`+02:00`), or `Z` for none.
#[must_use]
pub fn render_at(format: &str, millis: i64, offset: i64) -> String {
    let first = format.split("||").next().unwrap_or_default();
    match first {
        "epoch_millis" | "epoch_second" => render(first, millis),
        "strict_date_optional_time"
        | "date_optional_time"
        | "strict_date_optional_time_nanos"
        | "strict_date_time"
        | "date_time" => {
            let mut text = pattern("yyyy-MM-dd'T'HH:mm:ss.SSS", millis + offset, 0);
            if offset == 0 {
                text.push('Z');
            } else {
                let minutes = offset.abs() / 60_000;
                let sign = if offset < 0 { '-' } else { '+' };
                let _ = write!(text, "{sign}{:02}:{:02}", minutes / 60, minutes % 60);
            }
            text
        }
        pattern_text => pattern(pattern_text, millis, offset),
    }
}

/// `millis` as local time `offset` milliseconds from UTC in a Java pattern ([`crate::java_time`]); in the ISO
/// format when the pattern is not one Edgewit reads.
fn pattern(pattern: &str, millis: i64, offset: i64) -> String {
    let iso = "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'";
    Pattern::compile(pattern, Names::Root)
        .or_else(|_| Pattern::compile(iso, Names::Root))
        .map(|pattern| pattern.format(millis, offset))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
