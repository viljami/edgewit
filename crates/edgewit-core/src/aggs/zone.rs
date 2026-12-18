//! A `date_histogram`'s `time_zone`: buckets start at local midnight (or the local hour, week, month) in that zone,
//! and `key_as_string` shows the local time with its offset, as OpenSearch rounds with `java.time`. A zone is a
//! fixed offset (`UTC`, `Z`, `+02:00`, `-0530`) or an IANA name such as `Europe/Helsinki`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/date-histogram/>

use jiff::{
    Timestamp,
    civil::DateTime,
    tz::{AmbiguousOffset, TimeZone},
};

/// A time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    /// A fixed offset from UTC, in milliseconds.
    Fixed(i64),
    Named(TimeZone),
}

impl Default for Zone {
    fn default() -> Self {
        Self::UTC
    }
}

impl Zone {
    pub const UTC: Self = Self::Fixed(0);

    /// Reads a zone id as `java.time.ZoneId.of` does; `None` when it names no zone.
    #[must_use]
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "Z" | "UTC" | "GMT" | "UT" => return Some(Self::UTC),
            _ => {}
        }
        let offset = id
            .strip_prefix("UTC")
            .or_else(|| id.strip_prefix("GMT"))
            .unwrap_or(id);
        if let Some(millis) = fixed_offset(offset) {
            return Some(Self::Fixed(millis));
        }
        jiff::tz::db().get(id).ok().map(Self::Named)
    }

    /// The offset from UTC, in milliseconds, at the instant `utc`.
    #[must_use]
    pub fn offset_at(&self, utc: i64) -> i64 {
        match self {
            Self::Fixed(offset) => *offset,
            Self::Named(tz) => Timestamp::from_millisecond(utc).map_or(0, |instant| {
                i64::from(tz.to_offset(instant).seconds()) * 1000
            }),
        }
    }

    /// The instant a local time names: the earlier one when clocks go back, the first after the gap when they go
    /// forward, as `java.time` resolves them.
    #[must_use]
    pub fn to_utc(&self, local: i64) -> i64 {
        match self {
            Self::Fixed(offset) => local - offset,
            Self::Named(tz) => {
                let Ok(civil) =
                    Timestamp::from_millisecond(local).map(|at| TimeZone::UTC.to_datetime(at))
                else {
                    return local;
                };
                earliest(tz, civil).unwrap_or_else(|| after_gap(tz, civil, local))
            }
        }
    }

    /// Whether the zone's offset never changes.
    #[must_use]
    pub fn fixed(&self) -> Option<i64> {
        match self {
            Self::Fixed(offset) => Some(*offset),
            Self::Named(_) => None,
        }
    }
}

/// The earlier instant a local time names, or `None` when it falls in a gap.
fn earliest(tz: &TimeZone, civil: DateTime) -> Option<i64> {
    let ambiguous = tz.to_ambiguous_timestamp(civil);
    if matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return None;
    }
    ambiguous.earlier().ok().map(Timestamp::as_millisecond)
}

/// The first instant after a local time that falls in a gap (clocks went forward).
fn after_gap(tz: &TimeZone, civil: DateTime, local: i64) -> i64 {
    let mut probe = civil;
    for _ in 0..(4 * 60) {
        let Ok(next) = probe.checked_add(jiff::SignedDuration::from_mins(1)) else {
            break;
        };
        probe = next;
        if let Some(at) = earliest(tz, probe) {
            return at;
        }
    }
    local
}

/// `+h`, `+hh`, `+hh:mm`, `+hhmm` (or `-`), in milliseconds.
fn fixed_offset(text: &str) -> Option<i64> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let (hours, minutes) = match rest.len() {
        1 | 2 => (rest, "0"),
        4 => (&rest[..2], &rest[2..]),
        5 if rest.as_bytes()[2] == b':' => (&rest[..2], &rest[3..]),
        _ => return None,
    };
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    (hours <= 18 && minutes < 60).then_some(sign * (hours * 3_600_000 + minutes * 60_000))
}

#[cfg(test)]
mod tests;
