//! When a rollup job runs: every so often from a start, or at the times of a cron expression.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::invalid;
use crate::{
    error::IndexError,
    json_tree::Node,
    search::{
        given::{self, object},
        params::text,
    },
    sm::cron::times::Times,
};

/// The units OpenSearch's job scheduler knows, with their milliseconds.
const UNITS: [(&str, i64); 4] = [
    ("Hours", 3_600_000),
    ("Seconds", 1000),
    ("Days", 86_400_000),
    ("Minutes", 60_000),
];

/// The other units that Java has, which the scheduler refuses with its own message.
const OTHER_UNITS: [&str; 12] = [
    "NANOS",
    "MICROS",
    "MILLIS",
    "HALF_DAYS",
    "WEEKS",
    "MONTHS",
    "YEARS",
    "DECADES",
    "CENTURIES",
    "MILLENNIA",
    "ERAS",
    "FOREVER",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Schedule {
    /// Every `period` `unit`s from `start_time` (epoch milliseconds), each `delay` milliseconds later.
    Interval {
        start_time: i64,
        period: i64,
        /// One of [`UNITS`], or `Millis` in a job from before release 25.
        unit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay: Option<i64>,
    },
    Cron(Times),
}

impl Schedule {
    /// Reads `schedule`. An interval without a start counts from `now`.
    pub(super) fn read(node: &Node, now: i64) -> Result<Self, IndexError> {
        let kinds = object(node)?;
        let Some(kind) = kinds.first() else {
            return Err(invalid("Invalid schedule document object."));
        };
        let schedule = match kind.name.as_str() {
            "cron" => Self::Cron(Times::read(&kind.value)?),
            "interval" => interval(&kind.value, now)?,
            other => return Err(invalid(format!("Unknown schedule type {other}"))),
        };
        // OpenSearch takes what follows the first schedule for a field of the job.
        match kinds.get(1) {
            Some(second) => Err(super::parse::unknown(&second.name)),
            None => Ok(schedule),
        }
    }

    /// The schedule of a continuous job, which waits for `delay` instead of a delay of its own.
    pub(super) fn delayed(&mut self, by: Option<i64>) {
        match self {
            Self::Interval { delay, .. } | Self::Cron(Times { delay, .. }) => {
                if *delay != by {
                    *delay = Some(by.unwrap_or(0));
                }
            }
        }
    }

    pub(super) fn render(&self) -> Value {
        match self {
            Self::Cron(times) => times.render(),
            Self::Interval {
                start_time,
                period,
                unit,
                delay,
            } => json!({"interval": {
                "start_time": start_time, "period": period, "unit": unit,
                "schedule_delay": delay.unwrap_or(0),
            }}),
        }
    }

    /// The first run after `now`, the end of time when there is none.
    #[must_use]
    pub fn next_after(&self, now: i64) -> i64 {
        match self {
            Self::Cron(times) => times.next_after(now).ok().flatten().unwrap_or(i64::MAX),
            Self::Interval {
                start_time,
                period,
                unit,
                delay,
            } => {
                let start = start_time.saturating_add(delay.unwrap_or(0));
                if now < start {
                    return start;
                }
                let every = period.saturating_mul(millis(unit)).max(1);
                let gone = now.saturating_sub(start) / every;
                start.saturating_add(gone.saturating_add(1).saturating_mul(every))
            }
        }
    }
}

/// How long the unit is. `MILLIS` is one of jobs from before release 25.
fn millis(unit: &str) -> i64 {
    let found = UNITS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(unit));
    found.map_or(1, |(_, millis)| *millis)
}

fn interval(node: &Node, now: i64) -> Result<Schedule, IndexError> {
    let (mut start, mut period, mut unit, mut delay) = (None, 0, None, None);
    for field in node.fields().unwrap_or_default() {
        let value = &field.value;
        match field.name.as_str() {
            "start_time" => start = Some(given::long(value)?),
            "period" => period = given::int(value)?.into(),
            "unit" => unit = Some(known(text(value)?)?),
            "schedule_delay" => delay = Some(given::long(value)?),
            other => return Err(invalid(format!("Unknown interval field {other}"))),
        }
    }
    let mut used = UNITS.iter().map(|(name, _)| *name);
    let used = used.find(|name| {
        unit.as_ref()
            .is_some_and(|unit| unit.eq_ignore_ascii_case(name))
    });
    let Some(used) = used else {
        let shown = unit.unwrap_or_else(|| "null".to_owned());
        return Err(invalid(format!(
            "Interval unit {shown} is not supported, expects [Hours, Seconds, Days, Minutes]"
        )));
    };
    if delay.is_some() && start.is_none() {
        return Err(invalid("A schedule_delay needs a start_time"));
    }
    if period < 1 {
        return Err(invalid(
            "Rollup job schedule interval must be greater than 0",
        ));
    }
    Ok(Schedule::Interval {
        start_time: start.unwrap_or(now),
        period,
        unit: used.to_owned(),
        delay,
    })
}

/// `unit`, when Java has one of its name.
fn known(unit: String) -> Result<String, IndexError> {
    let name = unit.to_uppercase();
    let mut names = UNITS.iter().map(|(name, _)| name).chain(&OTHER_UNITS);
    if names.any(|known| known.eq_ignore_ascii_case(&name)) {
        return Ok(unit);
    }
    Err(invalid(format!(
        "No enum constant java.time.temporal.ChronoUnit.{name}"
    )))
}

#[cfg(test)]
mod tests;
