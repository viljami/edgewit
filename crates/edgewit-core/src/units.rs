//! OpenSearch's time and byte-size values (`TimeValue`, `ByteSizeValue`), as rollover conditions and ISM transitions
//! take them.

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

#[cfg(test)]
mod tests;
