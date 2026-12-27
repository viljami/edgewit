//! Lengths of time as OpenSearch writes them, such as `10s`.

use std::time::Duration;

use crate::Refusal;

/// The units, with how many nanoseconds each has. `ms` comes before `s`, and `micros` and `nanos` before both.
const UNITS: [(&str, u64); 7] = [
    ("nanos", 1),
    ("micros", 1_000),
    ("ms", 1_000_000),
    ("s", 1_000_000_000),
    ("m", 60_000_000_000),
    ("h", 3_600_000_000_000),
    ("d", 86_400_000_000_000),
];

/// The length of time that `text` says, for the setting `name`.
///
/// # Errors
///
/// It says none.
pub fn parse(text: &str, name: &str) -> Result<Duration, Refusal> {
    let lower = text.trim().to_lowercase();
    if lower == "0" {
        return Ok(Duration::ZERO);
    }
    let begun = format!("failed to parse setting [{name}] with value [{text}] as a time value");
    let found = UNITS.iter().find_map(|(unit, nanos)| {
        let number = lower.strip_suffix(unit)?;
        Some((number.trim(), nanos))
    });
    let Some((number, nanos)) = found else {
        let reason = format!("{begun}: unit is missing or unrecognized");
        return Err(Refusal::bad(reason));
    };
    let whole = number.parse::<u64>().ok();
    let length = whole.and_then(|number| number.checked_mul(*nanos));
    length
        .map(Duration::from_nanos)
        .ok_or_else(|| Refusal::bad(begun))
}

#[cfg(test)]
mod tests;
