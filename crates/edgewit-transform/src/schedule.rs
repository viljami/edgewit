//! When a transform runs: every so often from a start, or by a cron expression in a time zone.

use edgewit_core::sm::cron::Cron;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use crate::Refusal;

const MINUTE: i64 = 60_000;

/// The units of an interval, with how many milliseconds each has.
const UNITS: [(&str, i64); 4] = [
    ("DAYS", 24 * 60 * MINUTE),
    ("MINUTES", MINUTE),
    ("SECONDS", 1000),
    ("HOURS", 60 * MINUTE),
];

#[derive(Debug, Clone)]
pub enum Schedule {
    Interval {
        /// In milliseconds since 1970.
        start: i64,
        period: i64,
        /// As the client wrote it.
        unit: String,
        /// The unit in milliseconds.
        millis: i64,
    },
    Cron {
        expression: String,
        timezone: String,
        cron: Cron,
        zone: TimeZone,
    },
}

impl Schedule {
    /// The `schedule` of a transform that is written at `now`, from when an interval without a start counts.
    ///
    /// # Errors
    ///
    /// It is neither an interval nor a cron expression that can be used.
    pub fn parse(value: &Value, now: i64) -> Result<Self, Refusal> {
        let mut kinds = value.as_object().into_iter().flatten();
        let (Some((kind, value)), None) = (kinds.next(), kinds.next()) else {
            return Err(Refusal::bad("Invalid schedule document object."));
        };
        let empty = Map::new();
        let fields = value.as_object().unwrap_or(&empty);
        match kind.as_str() {
            "interval" => interval(fields, now),
            "cron" => cron(fields),
            _ => Err(Refusal::bad(format!("Unknown schedule type {kind}"))),
        }
    }

    #[must_use]
    pub fn render(&self) -> Value {
        match self {
            Self::Interval {
                start,
                period,
                unit,
                ..
            } => json!({"interval": {"start_time": start, "period": period, "unit": unit}}),
            Self::Cron {
                expression,
                timezone,
                ..
            } => json!({"cron": {"expression": expression, "timezone": timezone}}),
        }
    }

    /// The first run after `after`, in milliseconds since 1970. `None` when a cron expression never comes, such as on
    /// 30 February.
    #[must_use]
    pub fn next(&self, after: i64) -> Option<i64> {
        match self {
            Self::Interval {
                start,
                period,
                millis,
                ..
            } => {
                if after < *start {
                    return Some(*start);
                }
                let every = period.checked_mul(*millis)?;
                let gone = after.checked_sub(*start)? / every;
                start.checked_add(every.checked_mul(gone + 1)?)
            }
            Self::Cron { cron, zone, .. } => cron.next_after(after, zone),
        }
    }
}

fn interval(fields: &Map<String, Value>, now: i64) -> Result<Schedule, Refusal> {
    let known = ["start_time", "period", "unit"];
    if let Some(other) = fields.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(Refusal::bad(format!("Unknown interval field {other}")));
    }
    let unit = fields.get("unit").and_then(Value::as_str);
    let upper = unit.map(str::to_uppercase);
    let found = UNITS
        .iter()
        .find(|(name, _)| upper.as_deref() == Some(*name));
    let (Some(unit), Some((_, millis))) = (unit, found) else {
        return Err(Refusal::bad(upper.map_or_else(
            || {
                "Interval unit null is not supported, expects [Days, Minutes, Seconds, Hours]"
                    .to_owned()
            },
            |unit| format!("No enum constant java.time.temporal.ChronoUnit.{unit}"),
        )));
    };
    let period = fields.get("period").and_then(Value::as_i64).unwrap_or(0);
    if period < 1 {
        return Err(Refusal::bad(
            "Transform job schedule interval must be greater than 0",
        ));
    }
    let start = fields.get("start_time").and_then(Value::as_i64);
    Ok(Schedule::Interval {
        start: start.unwrap_or(now),
        period,
        unit: unit.to_owned(),
        millis: *millis,
    })
}

fn cron(fields: &Map<String, Value>) -> Result<Schedule, Refusal> {
    let text = |name: &str| fields.get(name).and_then(Value::as_str).unwrap_or_default();
    let (expression, timezone) = (text("expression"), text("timezone"));
    let parts = expression.split_whitespace().count();
    if parts != 5 {
        return Err(Refusal::bad(format!(
            "Cron expression contains {parts} parts but we expect one of [5]"
        )));
    }
    Ok(Schedule::Cron {
        expression: expression.to_owned(),
        timezone: timezone.to_owned(),
        cron: Cron::parse(expression).map_err(Refusal::bad)?,
        zone: zone(timezone)?,
    })
}

/// The time zone `name`.
pub(crate) fn zone(name: &str) -> Result<TimeZone, Refusal> {
    let found = jiff::fmt::temporal::DateTimeParser::new().parse_time_zone(name);
    found.map_err(|_| Refusal::bad(format!("Unknown time-zone ID: {name}")))
}

#[cfg(test)]
mod tests;
