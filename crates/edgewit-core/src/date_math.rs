//! OpenSearch date math in range bounds: `now-7d/d`, `2026-01-01||+1M`, with rounding up for `gt` and `lte`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#date-math>

use std::cell::Cell;

use crate::{
    aggs::zone::Zone,
    date_format::{self, Fill, civil_from_days, days_from_civil, month_length},
    error::IndexError,
    java_time::Parsed,
    moment::Moment,
};

thread_local! {
    /// Whether this thread read a `now` since [`watching`] began.
    static READ_NOW: Cell<bool> = const { Cell::new(false) };
}

/// Runs `work`, and answers whether what it made depends on the time.
pub fn watching<T>(work: impl FnOnce() -> T) -> (T, bool) {
    let before = READ_NOW.replace(false);
    let made = work();
    let has_read = READ_NOW.get();
    READ_NOW.set(before || has_read);
    (made, has_read)
}

/// Says that what this thread works on depends on the time.
pub fn reads_now() {
    READ_NOW.set(true);
}

const DAY: i64 = 86_400_000;

/// The last nanosecond of a millisecond.
const LAST_NANO: u32 = 999_999;

/// `expr` in epoch milliseconds: an anchor (`now`, or a date in `format` followed by `||`) and then operations
/// (`+1d`, `-2h`, `/M`). With `round_up`, a rounding goes to the last millisecond of its unit, and a partial date to
/// the last millisecond it covers, as OpenSearch does for `gt` and `lte`. A date without an offset is a local time in
/// `zone`, whose days the operations count.
///
/// # Errors
///
/// OpenSearch's `parse_exception` when the anchor or an operation does not parse.
pub fn resolve(
    expr: &str,
    format: &str,
    now: i64,
    round_up: bool,
    zone: &Zone,
) -> Result<i64, IndexError> {
    moment(expr, format, now, round_up, zone).map(|moment| moment.millis)
}

/// As [`resolve`], to the nanosecond: rounding up goes to the last one of its unit.
///
/// # Errors
///
/// Those of [`resolve`].
pub fn moment(
    expr: &str,
    format: &str,
    now: i64,
    round_up: bool,
    zone: &Zone,
) -> Result<Moment, IndexError> {
    let instant = |text: &str, fill| {
        date_format::read_exactly(format, text, fill)
            .map(|read| Moment {
                millis: match read.parsed {
                    Parsed::Offset(at, _) => at,
                    Parsed::Local(local) | Parsed::Instant(local) => zone.instant(local, Some(0)),
                },
                nanos: read.nanos,
            })
            .ok_or_else(|| unparsable(text, format))
    };
    let (anchor, math) = if let Some(math) = expr.strip_prefix("now") {
        reads_now();
        (Moment::at(now), math)
    } else if let Some((date, math)) = expr.split_once("||") {
        (instant(date, Fill::Start)?, math)
    } else {
        return instant(expr, if round_up { Fill::End } else { Fill::Start });
    };
    moved(anchor, math, round_up, zone)
}

/// OpenSearch's error for a date that does not parse in `format`.
#[must_use]
pub fn unparsable(text: &str, format: &str) -> IndexError {
    if text.is_empty() {
        return IndexError::parse("cannot parse empty date");
    }
    let cause = date_format::unreadable(text, format);
    let reason = format!("{0}: [{0}]", cause.reason);
    IndexError::parse(reason).with_caused_by(cause)
}

/// The instant `time` after the operations `math` (`+1d`, `/M`) on its local time in `zone`; `None` when one does not
/// parse.
#[must_use]
pub fn apply(time: i64, math: &str, round_up: bool, zone: &Zone) -> Option<i64> {
    moved(Moment::at(time), math, round_up, zone)
        .ok()
        .map(|moment| moment.millis)
}

/// As [`apply`], to the nanosecond, with OpenSearch's error for operations that do not parse.
fn moved(moment: Moment, math: &str, round_up: bool, zone: &Zone) -> Result<Moment, IndexError> {
    let truncated = || IndexError::parse(format!("truncated date math [{math}]"));
    let Moment {
        millis: mut time,
        mut nanos,
    } = moment;
    let mut rest = math;
    while let Some(op) = rest.chars().next() {
        let sign = match op {
            '/' | '+' => 1,
            '-' => -1,
            _ => {
                let why = format!("operator not supported for date math [{math}]");
                return Err(IndexError::parse(why));
            }
        };
        rest = &rest[1..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let (written, after) = rest.split_at(digits);
        let unit = after.chars().next().ok_or_else(truncated)?;
        let amount: i32 = if written.is_empty() {
            1
        } else {
            written
                .parse()
                .map_err(|_| IndexError::number_format(written))?
        };
        rest = &after[unit.len_utf8()..];
        let after = if op != '/' {
            add(time, sign * i64::from(amount), unit, zone)
        } else if amount == 1 {
            nanos = if round_up { LAST_NANO } else { 0 };
            round(time, unit, round_up, zone)
        } else {
            return Err(IndexError::parse(format!(
                "rounding `/` can only be used on single unit types [{math}]"
            )));
        };
        time = after.ok_or_else(|| {
            IndexError::parse(format!(
                "unit [{unit}] not supported for date math [{math}]"
            ))
        })?;
    }
    Ok(Moment {
        millis: time,
        nanos,
    })
}

/// Hours and less are added to the instant, days and more to the local time.
fn add(time: i64, amount: i64, unit: char, zone: &Zone) -> Option<i64> {
    let offset = zone.offset_at(time);
    let local = time + offset;
    let moved = match unit {
        'h' | 'H' => return time.checked_add(amount.checked_mul(3_600_000)?),
        'm' => return time.checked_add(amount.checked_mul(60_000)?),
        's' => return time.checked_add(amount.checked_mul(1000)?),
        'w' => local.checked_add(amount.checked_mul(7 * DAY)?)?,
        'd' => local.checked_add(amount.checked_mul(DAY)?)?,
        'M' => add_months(local, amount),
        'y' => add_months(local, amount * 12),
        _ => return None,
    };
    Some(zone.instant(moved, Some(offset)))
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

/// `time` rounded down to its `unit` in `zone`, or with `round_up` to the unit's last millisecond.
fn round(time: i64, unit: char, round_up: bool, zone: &Zone) -> Option<i64> {
    let offset = zone.offset_at(time);
    let local = time + offset;
    let days = local.div_euclid(DAY);
    let start = match unit {
        'y' => days_from_civil(civil_from_days(days).0, 1, 1) * DAY,
        'M' => {
            let (year, month, _) = civil_from_days(days);
            days_from_civil(year, month, 1) * DAY
        }
        // Weeks start on Monday; 1970-01-01 was a Thursday.
        'w' => (days - (days + 3).rem_euclid(7)) * DAY,
        'd' => days * DAY,
        'h' | 'H' => local - local.rem_euclid(3_600_000),
        'm' => local - local.rem_euclid(60_000),
        's' => local - local.rem_euclid(1000),
        _ => return None,
    };
    let start = zone.instant(start, Some(offset));
    if round_up {
        return Some(add(start, 1, unit, zone)? - 1);
    }
    Some(start)
}

#[cfg(test)]
mod tests;
