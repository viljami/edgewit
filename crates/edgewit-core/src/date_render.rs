//! Epoch milliseconds as text in a date `format`, as aggregations show dates (`key_as_string`, `value_as_string`).
//! The first of `||`-separated formats renders; built-in ISO formats render as `2026-01-02T03:04:05.006Z`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/>

use std::fmt::Write;

use crate::date_format::civil_from_days;

const MILLIS_PER_DAY: i64 = 86_400_000;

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
        | "date_time" => pattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", millis),
        pattern_text => pattern(pattern_text, millis),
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
            let mut text = pattern("yyyy-MM-dd'T'HH:mm:ss.SSS", millis + offset);
            if offset == 0 {
                text.push('Z');
            } else {
                let minutes = offset.abs() / 60_000;
                let sign = if offset < 0 { '-' } else { '+' };
                let _ = write!(text, "{sign}{:02}:{:02}", minutes / 60, minutes % 60);
            }
            text
        }
        pattern_text => pattern(pattern_text, millis + offset),
    }
}

/// A Java-style pattern of `yyyy`, `MM`, `dd`, `HH`, `mm`, `ss`, `SSS`, quoted text and other literal characters.
fn pattern(pattern: &str, millis: i64) -> String {
    let (year, month, day) = civil_from_days(millis.div_euclid(MILLIS_PER_DAY));
    let of_day = millis.rem_euclid(MILLIS_PER_DAY);
    let fields = |c: char| -> Option<i64> {
        Some(match c {
            'y' | 'u' => year,
            'M' => i64::from(month),
            'd' => i64::from(day),
            'H' => of_day / 3_600_000,
            'm' => of_day / 60_000 % 60,
            's' => of_day / 1000 % 60,
            'S' => of_day % 1000,
            _ => return None,
        })
    };
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            out.extend(chars.by_ref().take_while(|&c| c != '\''));
            continue;
        }
        let Some(value) = fields(c).filter(|_| c.is_ascii_alphabetic()) else {
            out.push(c);
            continue;
        };
        let mut width = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            width += 1;
        }
        let value = if (c == 'y' || c == 'u') && width == 2 {
            value.rem_euclid(100)
        } else {
            value
        };
        let _ = write!(out, "{value:0width$}");
    }
    out
}

#[cfg(test)]
mod tests;
