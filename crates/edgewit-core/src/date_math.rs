//! OpenSearch date math in range bounds: `now-7d/d`, `2026-01-01||+1M`, with rounding up for `gt` and `lte`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#date-math>

use crate::{
    date_format::{self, Fill, civil_from_days, days_from_civil, month_length},
    error::IndexError,
};

const DAY: i64 = 86_400_000;

/// `expr` in epoch milliseconds: an anchor (`now`, or a date in `format` followed by `||`) and then operations
/// (`+1d`, `-2h`, `/M`). With `round_up`, a rounding goes to the last millisecond of its unit, and a partial date to
/// the last millisecond it covers, as OpenSearch does for `gt` and `lte`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` when the anchor or an operation does not parse.
pub fn resolve(expr: &str, format: &str, now: i64, round_up: bool) -> Result<i64, IndexError> {
    let fill = if round_up { Fill::End } else { Fill::Start };
    let (anchor, math) = if let Some(math) = expr.strip_prefix("now") {
        (now, math)
    } else if let Some((date, math)) = expr.split_once("||") {
        (
            date_format::parse(format, date, Fill::Start)
                .ok_or_else(|| unparsable(date, format))?,
            math,
        )
    } else {
        return date_format::parse(format, expr, fill).ok_or_else(|| unparsable(expr, format));
    };
    apply(anchor, math, round_up)
        .ok_or_else(|| IndexError::parse(format!("operator not supported for date math [{math}]")))
}

/// OpenSearch's error for a date that does not parse in `format`.
#[must_use]
pub fn unparsable(text: &str, format: &str) -> IndexError {
    let reason = format!("failed to parse date field [{text}] with format [{format}]");
    IndexError::parse(format!("{reason}: [{reason}]"))
}

/// `time` after the operations `math` (`+1d`, `/M`); `None` when one does not parse.
#[must_use]
pub fn apply(mut time: i64, math: &str, round_up: bool) -> Option<i64> {
    let mut rest = math;
    while let Some(op) = rest.chars().next() {
        rest = &rest[1..];
        if op == '/' {
            let unit = rest.chars().next()?;
            rest = &rest[1..];
            time = round(time, unit, round_up)?;
            continue;
        }
        let sign = match op {
            '+' => 1,
            '-' => -1,
            _ => return None,
        };
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let amount: i64 = if digits == 0 {
            1
        } else {
            rest[..digits].parse().ok()?
        };
        rest = &rest[digits..];
        let unit = rest.chars().next()?;
        rest = &rest[1..];
        time = add(time, sign * amount, unit)?;
    }
    Some(time)
}

fn add(time: i64, amount: i64, unit: char) -> Option<i64> {
    let fixed = match unit {
        'w' => 7 * DAY,
        'd' => DAY,
        'h' | 'H' => 3_600_000,
        'm' => 60_000,
        's' => 1000,
        'M' => return Some(add_months(time, amount)),
        'y' => return Some(add_months(time, amount * 12)),
        _ => return None,
    };
    time.checked_add(amount.checked_mul(fixed)?)
}

/// `time` moved by `months`, keeping the time of day and clamping the day to the new month's length.
fn add_months(time: i64, months: i64) -> i64 {
    let (days, in_day) = (time.div_euclid(DAY), time.rem_euclid(DAY));
    let (year, month, day) = civil_from_days(days);
    let total = year * 12 + i64::from(month) - 1 + months;
    let (year, month) = (
        total.div_euclid(12),
        u32::try_from(total.rem_euclid(12) + 1).unwrap_or(1),
    );
    let day = day.min(month_length(year, month));
    days_from_civil(year, month, day) * DAY + in_day
}

/// `time` rounded down to its `unit`, or with `round_up` to the unit's last millisecond.
fn round(time: i64, unit: char, round_up: bool) -> Option<i64> {
    let (days, in_day) = (time.div_euclid(DAY), time.rem_euclid(DAY));
    let (start, next) = match unit {
        'y' => {
            let (year, _, _) = civil_from_days(days);
            (
                days_from_civil(year, 1, 1) * DAY,
                days_from_civil(year + 1, 1, 1) * DAY,
            )
        }
        'M' => {
            let (year, month, _) = civil_from_days(days);
            let start = days_from_civil(year, month, 1) * DAY;
            (start, add_months(start, 1))
        }
        'w' => {
            // Weeks start on Monday; 1970-01-01 was a Thursday.
            let monday = days - (days + 3).rem_euclid(7);
            (monday * DAY, (monday + 7) * DAY)
        }
        'd' => (days * DAY, (days + 1) * DAY),
        'h' | 'H' => {
            let start = days * DAY + in_day - in_day % 3_600_000;
            (start, start + 3_600_000)
        }
        'm' => {
            let start = days * DAY + in_day - in_day % 60_000;
            (start, start + 60_000)
        }
        's' => {
            let start = days * DAY + in_day - in_day % 1000;
            (start, start + 1000)
        }
        _ => return None,
    };
    Some(if round_up { next - 1 } else { start })
}

#[cfg(test)]
mod tests;
