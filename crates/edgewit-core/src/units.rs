//! OpenSearch's time and byte-size values (`TimeValue`, `ByteSizeValue`), as rollover conditions and ISM transitions
//! take them.

mod size;
mod time;

pub use size::{byte_size, parsed_size};
pub use time::time_value;

/// A time value such as `30d`, `12h`, `5m`, `10s` or `100ms`, in milliseconds. Units are case-insensitive; a bare
/// number has no unit and is refused, as in OpenSearch.
#[must_use]
pub fn time_ms(text: &str) -> Option<u64> {
    const UNITS: [(&str, f64); 7] = [
        ("nanos", 1e-6),
        ("micros", 1e-3),
        ("ms", 1.0),
        ("s", 1e3),
        ("m", 60e3),
        ("h", 3600e3),
        ("d", 86_400e3),
    ];
    scaled(text, &UNITS)
}

/// [`time_ms`] of a text that a request gives, where `1M` is refused as in OpenSearch: it would be a month. Policies saved
/// before Edgewit 18 may have it, as a minute.
#[must_use]
pub fn given_ms(text: &str) -> Option<u64> {
    time_ms(text).filter(|_| !text.trim_end().ends_with('M'))
}

/// A byte size such as `1gb`, `500mb` or `10b`, in bytes.
#[must_use]
pub fn bytes(text: &str) -> Option<u64> {
    const UNITS: [(&str, f64); 6] = [
        ("pb", 1_125_899_906_842_624.0),
        ("tb", 1_099_511_627_776.0),
        ("gb", 1_073_741_824.0),
        ("mb", 1_048_576.0),
        ("kb", 1024.0),
        ("b", 1.0),
    ];
    scaled(text, &UNITS)
}

/// `text` as a number followed by one of `units` (checked in order, so `ms` comes before `s`), times its factor.
fn scaled(text: &str, units: &[(&str, f64)]) -> Option<u64> {
    let lower = text.trim().to_lowercase();
    let (number, factor) = units.iter().find_map(|(unit, factor)| {
        lower
            .strip_suffix(unit)
            .filter(|number| {
                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
            .map(|number| (number.to_owned(), *factor))
    })?;
    let value: f64 = number.parse().ok()?;
    let scaled = (value * factor).round();
    (0.0..1.8e19)
        .contains(&scaled)
        .then(|| format!("{scaled:.0}").parse().ok())
        .flatten()
}

/// A size as OpenSearch's `ByteSizeValue` writes it, as in `_cat` and errors: bytes below 1 KiB (`208b`), else one decimal of the largest unit
/// without a trailing `.0` (`4.5kb`, `12mb`).
#[must_use]
pub fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["kb", "mb", "gb", "tb", "pb"];
    if bytes < 1024 {
        return format!("{bytes}b");
    }
    let mut unit = 0;
    let mut scale: u64 = 1024;
    while unit + 1 < UNITS.len() && bytes >= scale.saturating_mul(1024) {
        scale = scale.saturating_mul(1024);
        unit += 1;
    }
    // Whole tenths of the unit: the rest is left out, as in Java.
    let (bytes, scale) = (u128::from(bytes), u128::from(scale));
    let tenths = bytes * 10 / scale;
    let (whole, tenth) = (tenths / 10, tenths % 10);
    if tenth == 0 {
        format!("{whole}{}", UNITS[unit])
    } else {
        format!("{whole}.{tenth}{}", UNITS[unit])
    }
}

/// A time as OpenSearch's `TimeValue` writes it: one decimal of the largest unit, without a trailing `.0` (`1.5h`, `59.9s`,
/// `3ms`).
#[must_use]
pub fn time_text(ms: i64) -> String {
    const UNITS: [(i64, &str); 4] = [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "m"),
        (1000, "s"),
    ];
    let unit = UNITS.iter().find(|(length, _)| ms >= *length);
    let Some((length, unit)) = unit else {
        return format!("{ms}ms");
    };
    let (whole, tenth) = (ms / length, ms % length * 10 / length);
    if tenth == 0 {
        format!("{whole}{unit}")
    } else {
        format!("{whole}.{tenth}{unit}")
    }
}

/// The units of time above a nanosecond, in nanoseconds, longest first.
pub const TIME_UNITS: [(u64, &str); 6] = [
    (86_400_000_000_000, "d"),
    (3_600_000_000_000, "h"),
    (60_000_000_000, "m"),
    (1_000_000_000, "s"),
    (1_000_000, "ms"),
    (1000, "micros"),
];

/// A length of time as OpenSearch's `TimeValue` writes it: the largest unit it reaches, with one decimal when needed
/// (`150ms`, `1.5s`, `247.9micros`).
#[must_use]
pub fn nanos_text(nanos: u64) -> String {
    for (size, unit) in TIME_UNITS {
        if nanos >= size {
            let tenths = nanos / (size / 10);
            return if tenths.is_multiple_of(10) {
                format!("{}{unit}", tenths / 10)
            } else {
                format!("{}.{}{unit}", tenths / 10, tenths % 10)
            };
        }
    }
    if nanos == 0 {
        "0s".to_owned()
    } else {
        format!("{nanos}nanos")
    }
}

#[cfg(test)]
mod tests;
