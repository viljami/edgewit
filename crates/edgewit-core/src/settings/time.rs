//! Settings that are lengths of time.

use std::time::Duration;

use crate::{error::IndexError, units};

/// A time value as OpenSearch writes one (`500ms`, `30s`, `5m`; `0` without a unit), or `None` when it cannot be read.
pub(super) fn time_value(text: &str) -> Option<Duration> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let n = digits.parse::<u64>().ok()?;
    Some(match unit {
        "nanos" => Duration::from_nanos(n),
        "micros" => Duration::from_micros(n),
        "ms" => Duration::from_millis(n),
        "s" => Duration::from_secs(n),
        "" if n == 0 => Duration::ZERO,
        "m" => Duration::from_secs(n.saturating_mul(60)),
        "h" => Duration::from_secs(n.saturating_mul(3600)),
        "d" => Duration::from_secs(n.saturating_mul(86_400)),
        _ => return None,
    })
}

/// The time between refreshes that `value` of the setting `key` asks for; `None` for `-1`, which means never.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when `value` is not a time value, or less than `-1` milliseconds.
pub(super) fn refresh_interval(key: &str, value: &str) -> Result<Option<Duration>, IndexError> {
    let interval = units::time_value(key, value)?;
    let unit = value.trim().strip_prefix("-1").unwrap_or_default().trim();
    if ["s", "m", "h", "d"]
        .iter()
        .any(|longer| unit.eq_ignore_ascii_case(longer))
    {
        return Err(IndexError::illegal_argument(format!(
            "failed to parse value [{value}] for setting [{key}], must be >= [-1]"
        )));
    }
    Ok(interval)
}

/// Checks a time setting that may not be negative, with OpenSearch's messages.
pub(super) fn positive_time(key: &str, value: &str) -> Result<Duration, IndexError> {
    time_at_least(key, value, Duration::ZERO)
}

/// Checks a time setting with a lower bound of whole milliseconds, with OpenSearch's messages.
pub(super) fn time_at_least(key: &str, value: &str, min: Duration) -> Result<Duration, IndexError> {
    let too_short = || {
        IndexError::illegal_argument(format!(
            "failed to parse value [{value}] for setting [{key}], must be >= [{}ms]",
            min.as_millis()
        ))
    };
    if value
        .strip_prefix('-')
        .is_some_and(|rest| rest == "1" || time_value(rest).is_some())
    {
        return Err(too_short());
    }
    let time = time_value(value).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "failed to parse setting [{key}] with value [{value}] as a time value: unit is missing or unrecognized"
        ))
    })?;
    if time < min {
        return Err(too_short());
    }
    Ok(time)
}
