//! Synthetic sensor readings for `layout` (#141): one document per sensor and interval, in time order, like Ruuvi
//! Home Lite's, and the calendar month each falls in, for the one-index-per-month layout.

use serde_json::json;

/// 2025-01-01T00:00:00Z, the first reading.
pub const START_MS: i64 = 1_735_689_600_000;

const DAY_MS: i64 = 86_400_000;

/// The mapping both layouts use.
#[must_use]
pub fn mapping() -> serde_json::Value {
    json!({"mappings": {"properties": {
        "@timestamp": {"type": "date"},
        "sensorMac": {"type": "keyword"},
        "temperature": {"type": "double"},
        "humidity": {"type": "double"},
    }}})
}

/// The `n`th reading when `sensors` sensors report every `interval_ms`: its time and its source.
#[must_use]
pub fn reading(n: u64, sensors: u64, interval_ms: i64) -> (i64, String) {
    let step = i64::try_from(n / sensors).unwrap_or(i64::MAX);
    let sensor = n % sensors;
    let at = START_MS + step * interval_ms;
    // Deterministic, smooth and different per sensor; the values only need to be plausible.
    let phase = f64::from(u32::try_from(sensor).unwrap_or(0));
    let hours = f64::from(u32::try_from(step % 1_000_000).unwrap_or(0))
        * f64::from(u32::try_from(interval_ms / 1000).unwrap_or(60))
        / 3600.0;
    let temperature = 20.0 + 5.0 * (hours / 24.0 * std::f64::consts::TAU + phase).sin();
    let humidity = 50.0 + 10.0 * (hours / 12.0 * std::f64::consts::TAU + phase).cos();
    let source = json!({
        "@timestamp": at,
        "sensorMac": format!("AA:BB:CC:DD:EE:{sensor:02X}"),
        "temperature": (temperature * 100.0).round() / 100.0,
        "humidity": (humidity * 100.0).round() / 100.0,
    });
    (at, source.to_string())
}

/// `YYYY-MM` of the UTC day that holds `millis`.
#[must_use]
pub fn month(millis: i64) -> String {
    let (year, month) = year_month(millis.div_euclid(DAY_MS));
    format!("{year:04}-{month:02}")
}

/// The months from `from_ms` to `to_ms` (exclusive), in order, each once.
#[must_use]
pub fn months_between(from_ms: i64, to_ms: i64) -> Vec<String> {
    let mut months: Vec<String> = Vec::new();
    let mut day = from_ms.div_euclid(DAY_MS);
    while day * DAY_MS < to_ms {
        let name = month(day * DAY_MS);
        if months.last() != Some(&name) {
            months.push(name);
        }
        day += 1;
    }
    months
}

/// The civil year and month of a day count since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn year_month(days: i64) -> (i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month)
}

#[cfg(test)]
mod tests;
