//! Strict query parameters: each route accepts only its documented parameters, like OpenSearch.

use axum::http::Uri;

use crate::error::OpenSearchError;

/// Accepted on every route.
const GLOBAL: &[&str] = &["pretty"];

/// The value of the last `name` in the query, as OpenSearch reads repeated parameters.
#[must_use]
pub fn last<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// The last `name` as a boolean, like OpenSearch's `paramAsBoolean`: empty means `true`, and anything other than
/// `true` or `false` (case-sensitive) is an error.
///
/// # Errors
///
/// A 400 when the value is not a boolean.
pub fn boolean(params: &[(String, String)], name: &str) -> Result<Option<bool>, OpenSearchError> {
    last(params, name)
        .map(|value| match value {
            "" | "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(OpenSearchError::illegal_argument(format!(
                "Failed to parse value [{value}] as only [true] or [false] are allowed."
            ))),
        })
        .transpose()
}

/// `TimeValue` units, in the order OpenSearch tries them, so `ms` is not read as `s`.
const TIME_UNITS: &[&str] = &["nanos", "micros", "ms", "s", "m", "h", "d"];

/// Checks the last `name` as OpenSearch's `TimeValue.parseTimeValue` does: `-1`, `0`, or a whole number of at least
/// `-1` with a unit, like `5s` or `100ms`, case-insensitive. [`duration`] reads the accepted value.
///
/// # Errors
///
/// A 400 with OpenSearch's message when the value is not a time value.
pub fn time_value(params: &[(String, String)], name: &str) -> Result<(), OpenSearchError> {
    let Some(value) = last(params, name) else {
        return Ok(());
    };
    let normalized = value.to_ascii_lowercase();
    let normalized = normalized.trim();
    let setting =
        || format!("failed to parse setting [{name}] with value [{value}] as a time value");
    let Some(number) = TIME_UNITS
        .iter()
        .find_map(|unit| normalized.strip_suffix(unit))
    else {
        return if normalized == "-1" || normalized == "0" {
            Ok(())
        } else {
            Err(OpenSearchError::illegal_argument(format!(
                "{}: unit is missing or unrecognized",
                setting()
            )))
        };
    };
    let number = number.trim();
    match number.parse::<i64>() {
        Ok(count) if count < -1 => Err(OpenSearchError::illegal_argument(format!(
            "{}: negative durations are not supported",
            setting()
        ))),
        Ok(_) => Ok(()),
        Err(_) if number.parse::<f64>().is_ok() => Err(OpenSearchError::illegal_argument(format!(
            "failed to parse [{value}], fractional time values are not supported"
        ))),
        Err(_) => Err(OpenSearchError::illegal_argument(format!(
            "failed to parse [{value}]"
        ))),
    }
}

/// Rejects any parameter that is neither global nor in `allowed`, with OpenSearch's wording.
///
/// # Errors
///
/// A 400 naming every unrecognized parameter, sorted.
pub fn check(
    uri: &Uri,
    params: &[(String, String)],
    allowed: &[&str],
) -> Result<(), OpenSearchError> {
    let mut unknown: Vec<&str> = params
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !GLOBAL.contains(name) && !allowed.contains(name))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    unknown.dedup();
    let plural = if unknown.len() > 1 { "s" } else { "" };
    let names: Vec<String> = unknown.iter().map(|name| format!("[{name}]")).collect();
    Err(OpenSearchError::illegal_argument(format!(
        "request [{}] contains unrecognized parameter{plural}: {}",
        uri.path(),
        names.join(", ")
    )))
}

/// A time value that [`time_value`] accepted, as a duration; `None` for `-1`, which waits forever in OpenSearch and
/// here waits as long as the default.
#[must_use]
pub fn duration(value: &str) -> Option<std::time::Duration> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized == "0" {
        return Some(std::time::Duration::ZERO);
    }
    let (number, unit) = TIME_UNITS
        .iter()
        .find_map(|unit| normalized.strip_suffix(unit).map(|number| (number, *unit)))?;
    let count: u64 = number.trim().parse().ok()?;
    Some(match unit {
        "nanos" => std::time::Duration::from_nanos(count),
        "micros" => std::time::Duration::from_micros(count),
        "ms" => std::time::Duration::from_millis(count),
        "s" => std::time::Duration::from_secs(count),
        "m" => std::time::Duration::from_secs(count.saturating_mul(60)),
        "h" => std::time::Duration::from_secs(count.saturating_mul(3600)),
        _ => std::time::Duration::from_secs(count.saturating_mul(86_400)),
    })
}
