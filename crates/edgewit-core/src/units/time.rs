//! Time values as OpenSearch's `TimeValue.parseTimeValue` reads them for a request or a setting: `-1`, `0`, or a whole
//! number of at least `-1` with a unit, like `5s` or `100ms`, case-insensitive but for `m`: `1M` would be a month.

use std::time::Duration;

use crate::error::IndexError;

/// Nanoseconds in each unit, in the order OpenSearch tries them, so `ms` is not read as `s`.
const UNITS: [(&str, u64); 7] = [
    ("nanos", 1),
    ("micros", 1_000),
    ("ms", 1_000_000),
    ("s", 1_000_000_000),
    ("m", 60_000_000_000),
    ("h", 3_600_000_000_000),
    ("d", 86_400_000_000_000),
];

/// The time `value` of the setting or parameter `name`; `None` for `-1`, which OpenSearch reads as no limit.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when `value` is not a time value.
pub fn time_value(name: &str, value: &str) -> Result<Option<Duration>, IndexError> {
    let normalized = value.to_ascii_lowercase();
    let normalized = normalized.trim();
    let refused = |reason: &str| {
        Err(IndexError::illegal_argument(format!(
            "failed to parse setting [{name}] with value [{value}] as a time value: {reason}"
        )))
    };
    let Some((number, nanos)) = UNITS.iter().find_map(|(unit, nanos)| {
        normalized
            .strip_suffix(unit)
            .filter(|_| *unit != "m" || value.ends_with('m'))
            .map(|number| (number.trim(), *nanos))
    }) else {
        return match normalized {
            "-1" => Ok(None),
            "0" => Ok(Some(Duration::ZERO)),
            _ => refused("unit is missing or unrecognized"),
        };
    };
    match number.parse::<i64>() {
        Ok(-1) => Ok(None),
        Ok(count) => match u64::try_from(count) {
            Ok(count) => Ok(Some(Duration::from_nanos(count.saturating_mul(nanos)))),
            Err(_) => refused("negative durations are not supported"),
        },
        Err(_) => {
            let fraction = if number.parse::<f64>().is_ok() {
                ", fractional time values are not supported"
            } else {
                ""
            };
            let reason = format!("failed to parse [{value}]{fraction}");
            let cause = IndexError::number_format(number);
            Err(IndexError::illegal_argument(reason).with_caused_by(cause))
        }
    }
}
