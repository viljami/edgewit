//! When a monitor runs: every so often, or by a cron expression in a time zone.

use edgewit_core::sm::cron::Cron;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, object, text},
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The units of a period, with how long each is.
const UNITS: &[(&str, i64)] = &[
    ("SECONDS", 1000),
    ("MINUTES", MINUTE),
    ("HOURS", HOUR),
    ("DAYS", DAY),
];

/// How far back the run before is looked for, in steps, so that a frequent one is found quickly.
const BACK: &[i64] = &[HOUR, DAY, 32 * DAY, 366 * DAY];

#[derive(Debug, Clone)]
pub enum Schedule {
    Period {
        interval: i64,
        unit: &'static str,
    },
    Cron {
        expression: String,
        timezone: String,
        cron: Cron,
        zone: TimeZone,
    },
}

/// Two are the same when they are written the same.
impl PartialEq for Schedule {
    fn eq(&self, other: &Self) -> bool {
        self.render() == other.render()
    }
}

impl Schedule {
    /// The `schedule` of a monitor.
    ///
    /// # Errors
    ///
    /// It is neither a period nor a cron expression that can be used.
    pub fn parse(value: Option<&Value>) -> Result<Self, Refusal> {
        let missing = || Refusal::bad("Monitor schedule is null");
        let schedule = object(
            value.filter(|value| !value.is_null()).ok_or_else(missing)?,
            "schedule",
        )?;
        match (schedule.get("period"), schedule.get("cron")) {
            (Some(_), Some(_)) => Err(Refusal::bad("You can only specify one type of schedule.")),
            (Some(period), None) => period_of(object(period, "period")?),
            (None, Some(cron)) => cron_of(object(cron, "cron")?),
            (None, None) => Err(Refusal::bad("Schedule is null.")),
        }
    }

    #[must_use]
    pub fn render(&self) -> Value {
        match self {
            Self::Period { interval, unit } => {
                json!({"period": {"interval": interval, "unit": unit}})
            }
            Self::Cron {
                expression,
                timezone,
                ..
            } => json!({"cron": {"expression": expression, "timezone": timezone}}),
        }
    }

    /// The first run after `after`, in milliseconds since 1970. A period counts from `enabled`, when the monitor was
    /// turned on. `None` when a cron expression never comes, such as on 30 February.
    #[must_use]
    pub fn next(&self, enabled: i64, after: i64) -> Option<i64> {
        match self {
            Self::Period { interval, unit } => {
                let every = millis(*interval, unit);
                let gone = after.saturating_sub(enabled).max(0) / every;
                enabled.checked_add(every.checked_mul(gone + 1)?)
            }
            Self::Cron { cron, zone, .. } => cron.next_after(after, zone),
        }
    }

    /// The time that a run at `end` looks at begins here: one period before, or the run before by the cron expression.
    #[must_use]
    pub fn start_of(&self, end: i64) -> i64 {
        match self {
            Self::Period { interval, unit } => end.saturating_sub(millis(*interval, unit)),
            Self::Cron { cron, zone, .. } => BACK
                .iter()
                .find_map(|back| {
                    let runs = std::iter::successors(cron.next_after(end - back, zone), |at| {
                        cron.next_after(*at, zone)
                    });
                    runs.take_while(|at| *at < end).last()
                })
                .unwrap_or(end),
        }
    }
}

fn millis(interval: i64, unit: &str) -> i64 {
    let found = UNITS.iter().find(|(name, _)| *name == unit);
    interval.saturating_mul(found.map_or(MINUTE, |(_, millis)| *millis))
}

fn period_of(period: &Fields) -> Result<Schedule, Refusal> {
    let interval = period.get("interval").and_then(Value::as_i64).unwrap_or(0);
    if interval <= 0 {
        return Err(Refusal::bad("Interval is not allowed to be 0 or negative"));
    }
    let written = text(period, "unit")?.unwrap_or_default().to_uppercase();
    let unit = UNITS.iter().find(|(name, _)| *name == written);
    let (unit, _) = unit.ok_or_else(|| {
        Refusal::bad(format!(
            "No enum constant java.time.temporal.ChronoUnit.{written}"
        ))
    })?;
    Ok(Schedule::Period { interval, unit })
}

fn cron_of(cron: &Fields) -> Result<Schedule, Refusal> {
    let expression = text(cron, "expression")?
        .ok_or_else(|| Refusal::bad("Expression in cron schedule is null."))?;
    let timezone = text(cron, "timezone")?
        .ok_or_else(|| Refusal::bad("Timezone in cron schedule is null."))?;
    let parts = expression.split_whitespace().count();
    if parts != 5 {
        return Err(Refusal::bad(format!(
            "Cron expression contains {parts} parts but we expect one of [5]"
        )));
    }
    let zone = TimeZone::get(&timezone)
        .map_err(|_| Refusal::bad(format!("Timezone {timezone} is not supported")))?;
    let cron = Cron::parse(&expression).map_err(Refusal::bad)?;
    Ok(Schedule::Cron {
        expression,
        timezone,
        cron,
        zone,
    })
}

#[cfg(test)]
mod tests;
