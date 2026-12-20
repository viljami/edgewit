//! A job scheduler schedule, as snapshot management's `creation.schedule` and `deletion.schedule` take it (ADR
//! 0072): `{"cron": {"expression", "timezone"}}` or `{"interval": {"start_time", "period", "unit"}}`.

use jiff::tz::TimeZone;
use serde_json::Value;

use super::cron::Cron;
use crate::error::IndexError;

/// A parsed schedule.
#[derive(Debug, Clone)]
pub enum Schedule {
    Cron { cron: Cron, zone: TimeZone },
    Interval { start: i64, every_ms: i64 },
}

impl Schedule {
    /// Parses a schedule object.
    ///
    /// # Errors
    ///
    /// An `illegal_argument_exception` for a schedule that is neither a cron nor an interval, a malformed cron
    /// expression, an unknown time zone or a malformed interval.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        if let Some(cron) = value.get("cron") {
            let expression = cron["expression"].as_str().unwrap_or_default();
            let zone_name = cron["timezone"].as_str().unwrap_or("UTC");
            let zone = TimeZone::get(zone_name).map_err(|_| {
                IndexError::illegal_argument(format!("Unknown time-zone ID: {zone_name}"))
            })?;
            let cron = Cron::parse(expression).map_err(IndexError::illegal_argument)?;
            return Ok(Self::Cron { cron, zone });
        }
        if let Some(interval) = value.get("interval") {
            let unit_ms = match interval["unit"].as_str().unwrap_or_default() {
                "Minutes" | "MINUTES" => 60_000,
                "Hours" | "HOURS" => 3_600_000,
                "Days" | "DAYS" => 86_400_000,
                unit => {
                    return Err(IndexError::illegal_argument(format!(
                        "Unsupported interval unit [{unit}]: use Minutes, Hours or Days"
                    )));
                }
            };
            let period = interval["period"]
                .as_i64()
                .filter(|period| *period > 0)
                .ok_or_else(|| {
                    IndexError::illegal_argument("Interval period must be a positive integer")
                })?;
            return Ok(Self::Interval {
                start: interval["start_time"].as_i64().unwrap_or(0),
                every_ms: period * unit_ms,
            });
        }
        Err(IndexError::illegal_argument(
            "Invalid schedule: expected a cron or an interval schedule",
        ))
    }

    /// The first run after `after_ms`; `None` when there is none.
    #[must_use]
    pub fn next_after(&self, after_ms: i64) -> Option<i64> {
        match self {
            Self::Cron { cron, zone } => cron.next_after(after_ms, zone),
            Self::Interval { start, every_ms } => {
                if after_ms < *start {
                    return Some(*start);
                }
                Some(start + ((after_ms - start) / every_ms + 1) * every_ms)
            }
        }
    }
}

#[cfg(test)]
mod tests;
