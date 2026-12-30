//! A `time_zone`, of a query, a `date_range` or a `date_histogram`, in which buckets start at local midnight (or the local hour, week, month) in that zone,
//! and `key_as_string` shows the local time with its offset, as OpenSearch rounds with `java.time`. A zone is a
//! fixed offset (`UTC`, `Z`, `+02:00`, `-0530`) or an IANA name such as `Europe/Helsinki`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/date-histogram/>

use super::body;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
};
use jiff::{
    Timestamp,
    civil::DateTime,
    tz::{AmbiguousOffset, Offset, TimeZone},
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

    /// What [`Zone::parse`] reads as this zone.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Fixed(millis) => {
                let minutes = millis.abs() / 60_000;
                let sign = if *millis < 0 { '-' } else { '+' };
                format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
            }
            Self::Named(zone) => zone.iana_name().unwrap_or("UTC").to_owned(),
        }
    }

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
            .or_else(|| id.strip_prefix("UT"))
            .unwrap_or(id);
        if let Some(millis) = fixed_offset(offset) {
            return Some(Self::Fixed(millis));
        }
        jiff::tz::db().get(id).ok().map(Self::Named)
    }

    /// As [`Zone::parse`], for a query's `time_zone`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` with Java's reason when `id` names no zone.
    pub fn of_query(id: &str) -> Result<Self, IndexError> {
        Self::parsed(id).map_err(|error| {
            let why = IndexError::illegal_argument(format!("java.time.{}", java_reason(id)));
            why.with_caused_by(error)
        })
    }

    /// The `time_zone` with this `id`.
    ///
    /// # Errors
    ///
    /// Java's when it names no zone.
    pub fn parsed(id: &str) -> Result<Self, IndexError> {
        Self::parse(id).ok_or_else(|| java_error(id))
    }

    /// The `time_zone` that `field` gives an aggregation of type `agg`: a zone's id, or a number of hours from UTC.
    ///
    /// # Errors
    ///
    /// OpenSearch's `x_content_parse_exception` with Java's when it names no zone.
    pub fn of_agg(agg: &str, field: &Field) -> Result<Self, IndexError> {
        let id = match &field.value.kind {
            Kind::String(id) => id.clone(),
            Kind::Number(hours) => {
                let hours = hours.as_f64().unwrap_or_default().trunc();
                format!("{}{:02}", if hours < 0.0 { '-' } else { '+' }, hours.abs())
            }
            _ => return Err(body::mistyped(agg, field)),
        };
        Self::parse(&id).ok_or_else(|| body::refused(agg, field, field.value.pos, java_error(&id)))
    }

    /// The offset from UTC, in milliseconds, at the instant `utc`.
    #[must_use]
    pub fn offset_at(&self, utc: i64) -> i64 {
        match self {
            Self::Fixed(offset) => *offset,
            Self::Named(tz) => {
                // The first and the last year that the zone's rules are known for stand for all beyond them.
                let instant = Timestamp::from_millisecond(utc).unwrap_or(if utc < 0 {
                    Timestamp::MIN
                } else {
                    Timestamp::MAX
                });
                i64::from(tz.to_offset(instant).seconds()) * 1000
            }
        }
    }

    /// The instant a local time names: the earlier one when clocks go back, the first after the gap when they go
    /// forward, as the start of a day or another interval has it.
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

    /// The instant a local time names, as `ZonedDateTime.ofLocal` has it: of a time that clocks repeat, the one with
    /// the offset `preferred`, if any, or else the earlier one, and a time that they skip moves on by what they skip.
    #[must_use]
    pub fn instant(&self, local: i64, preferred: Option<i64>) -> i64 {
        let tz = match self {
            Self::Fixed(offset) => return local - offset,
            Self::Named(tz) => tz,
        };
        let Ok(at) = Timestamp::from_millisecond(local) else {
            return local;
        };
        let millis = |offset: Offset| i64::from(offset.seconds()) * 1000;
        let ambiguous = tz.to_ambiguous_timestamp(TimeZone::UTC.to_datetime(at));
        local
            - match ambiguous.offset() {
                AmbiguousOffset::Unambiguous { offset } => millis(offset),
                AmbiguousOffset::Fold { after, .. } if preferred == Some(millis(after)) => {
                    millis(after)
                }
                AmbiguousOffset::Fold { before, .. } | AmbiguousOffset::Gap { before, .. } => {
                    millis(before)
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

/// The exception `java.time.ZoneId.of` throws for an `id` that names no zone.
fn java_error(id: &str) -> IndexError {
    let reason = java_reason(id);
    let (class, why) = reason.split_once(": ").unwrap_or(("", &reason));
    let kind = if class.ends_with("RulesException") {
        ErrorKind::ZoneRulesException
    } else {
        ErrorKind::DateTimeException
    };
    IndexError::of(kind, why)
}

/// That exception as Java shows it, without the package that it is in.
fn java_reason(id: &str) -> String {
    let hours = id
        .strip_prefix(['+', '-'])
        .and_then(|rest| rest.get(..2)?.parse::<i64>().ok())
        .filter(|hours| *hours > 18);
    if let Some(hours) = hours {
        let hours = if id.starts_with('-') { -hours } else { hours };
        return format!(
            "DateTimeException: Zone offset hours not in valid range: value {hours} is not in the range -18 to 18"
        );
    }
    if id.len() < 2 || id.starts_with(['+', '-']) {
        return format!("DateTimeException: Invalid ID for ZoneOffset, invalid format: {id}");
    }
    let is_name = |(at, letter): (usize, char)| {
        letter.is_ascii_alphabetic()
            || letter == '/' && at > 0
            || at > 0 && (letter.is_ascii_digit() || "~._+-".contains(letter))
    };
    if !id.chars().enumerate().all(is_name) {
        return format!(
            "DateTimeException: Invalid ID for region-based ZoneId, invalid format: {id}"
        );
    }
    format!("zone.ZoneRulesException: Unknown time-zone ID: {id}")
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
