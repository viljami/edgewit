//! Index rollup jobs (ADR 0013): OpenSearch's `_plugins/_rollup` job, its validation with the index-management
//! plugin's messages, and its rendering. A job summarises a source index into a target index, one document per
//! bucket of its dimensions, holding the bucket's metrics (`run`); `jobs` keeps the jobs and their state.
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/rollup-api/>

pub mod jobs;
pub mod run;
pub mod search;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::IndexError;

/// What OpenSearch 3.10.1 reports as a job's `schema_version`.
pub const SCHEMA_VERSION: u64 = 31;

/// A rollup job as it was created, with the times the API reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub enabled: bool,
    pub schedule: Schedule,
    pub last_updated_time: i64,
    pub enabled_time: Option<i64>,
    pub description: String,
    pub source_index: String,
    pub target_index: String,
    pub page_size: u64,
    /// Milliseconds a continuous job waits after a bucket ends before it rolls the bucket up.
    pub delay: Option<i64>,
    pub continuous: bool,
    pub dimensions: Vec<Dimension>,
    pub metrics: Vec<MetricField>,
}

/// `schedule.interval`: every `period` `unit`s from `start_time` (epoch milliseconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub start_time: i64,
    pub period: u64,
    /// As the client spelled it (`Minutes`), shown as given.
    pub unit: String,
}

impl Schedule {
    /// The period in milliseconds.
    #[must_use]
    pub fn every_ms(&self) -> i64 {
        let unit: i64 = match self.unit.to_ascii_uppercase().as_str() {
            "MILLIS" => 1,
            "SECONDS" => 1000,
            "MINUTES" => 60_000,
            "HOURS" => 3_600_000,
            _ => 86_400_000,
        };
        i64::try_from(self.period)
            .unwrap_or(i64::MAX)
            .saturating_mul(unit)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    DateHistogram {
        source_field: String,
        /// `fixed_interval` or `calendar_interval`, as given.
        interval_kind: String,
        interval: String,
        /// The bucket width in milliseconds.
        interval_ms: i64,
    },
    Terms {
        source_field: String,
    },
    Histogram {
        source_field: String,
        interval: f64,
    },
}

impl Dimension {
    #[must_use]
    pub fn source_field(&self) -> &str {
        match self {
            Self::DateHistogram { source_field, .. }
            | Self::Terms { source_field }
            | Self::Histogram { source_field, .. } => source_field,
        }
    }

    /// The name OpenSearch gives the dimension in the target index: `<field>.<kind>`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::DateHistogram { .. } => "date_histogram",
            Self::Terms { .. } => "terms",
            Self::Histogram { .. } => "histogram",
        }
    }
}

/// The metrics a job keeps for one source field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricField {
    pub source_field: String,
    pub metrics: Vec<Metric>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Min,
    Max,
    Sum,
    Avg,
    ValueCount,
}

impl Metric {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Max => "max",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::ValueCount => "value_count",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "min" => Self::Min,
            "max" => Self::Max,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "value_count" => Self::ValueCount,
            _ => return None,
        })
    }
}

/// The fields a job body may have: OpenSearch's, including those it fills in itself.
const KNOWN: [&str; 18] = [
    "rollup_id",
    "enabled",
    "schedule",
    "last_updated_time",
    "enabled_time",
    "description",
    "schema_version",
    "source_index",
    "target_index",
    "metadata_id",
    "page_size",
    "delay",
    "continuous",
    "dimensions",
    "metrics",
    "roles",
    "user",
    "target_index_settings",
];

fn invalid(reason: impl Into<String>) -> IndexError {
    IndexError::illegal_argument(reason)
}

impl Job {
    /// Parses a `PUT _plugins/_rollup/jobs/<id>` body for a job created at `now_ms`.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty or invalid body; `illegal_argument_exception` with the index-management
    /// plugin's messages for what it refuses, and Edgewit's for what Edgewit does not support (ADR 0013).
    pub fn parse(id: &str, body: &[u8], now_ms: i64) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let value: Value = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
        let empty = Map::new();
        let rollup = value
            .get("rollup")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        if let Some(key) = rollup.keys().find(|key| !KNOWN.contains(&key.as_str())) {
            return Err(invalid(format!("Invalid field [{key}] found in Rollup.")));
        }
        let text = |key: &str| rollup.get(key).and_then(Value::as_str).map(str::to_owned);
        let schedule = schedule(rollup.get("schedule"), now_ms)?;
        let description =
            text("description").ok_or_else(|| invalid("Rollup description is null"))?;
        let source_index =
            text("source_index").ok_or_else(|| invalid("Rollup source index is null"))?;
        let target_index =
            text("target_index").ok_or_else(|| invalid("Rollup target index is null"))?;
        if source_index == target_index {
            return Err(invalid("Your source and target index cannot be the same"));
        }
        let page_size = rollup
            .get("page_size")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("Rollup page size is null"))?;
        if !(1..=10_000).contains(&page_size) {
            return Err(invalid("Page size must be between 1 and 10,000"));
        }
        let dimensions = dimensions(rollup.get("dimensions"))?;
        let metrics = metrics(rollup.get("metrics"))?;
        let enabled = rollup
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        Ok(Self {
            id: id.to_owned(),
            enabled,
            schedule,
            last_updated_time: now_ms,
            enabled_time: enabled.then_some(now_ms),
            description,
            source_index,
            target_index,
            page_size,
            delay: rollup.get("delay").and_then(Value::as_i64),
            continuous: rollup
                .get("continuous")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            dimensions,
            metrics,
        })
    }

    /// The `date_histogram` dimension every job has: its field and bucket width in milliseconds.
    #[must_use]
    pub fn date_histogram(&self) -> (&str, i64) {
        self.dimensions
            .iter()
            .find_map(|dimension| match dimension {
                Dimension::DateHistogram {
                    source_field,
                    interval_ms,
                    ..
                } => Some((source_field.as_str(), *interval_ms)),
                _ => None,
            })
            .unwrap_or(("", 1))
    }

    /// The job as OpenSearch shows it under `rollup`, with `metadata_id` from its state.
    #[must_use]
    pub fn render(&self, metadata_id: Option<&str>) -> Value {
        let dimensions: Vec<Value> = self
            .dimensions
            .iter()
            .map(|dimension| match dimension {
                Dimension::DateHistogram {
                    source_field,
                    interval_kind,
                    interval,
                    ..
                } => json!({"date_histogram": {
                    interval_kind: interval, "source_field": source_field, "target_field": source_field,
                    "timezone": "UTC", "format": null
                }}),
                Dimension::Terms { source_field } => {
                    json!({"terms": {"source_field": source_field, "target_field": source_field}})
                }
                Dimension::Histogram {
                    source_field,
                    interval,
                } => json!({"histogram": {
                    "source_field": source_field, "target_field": source_field, "interval": interval
                }}),
            })
            .collect();
        let metrics: Vec<Value> = self
            .metrics
            .iter()
            .map(|field| {
                let metrics: Vec<Value> = field
                    .metrics
                    .iter()
                    .map(|metric| json!({ metric.name(): {} }))
                    .collect();
                json!({"source_field": field.source_field, "metrics": metrics})
            })
            .collect();
        json!({
            "rollup_id": self.id,
            "enabled": self.enabled,
            "schedule": {"interval": {
                "start_time": self.schedule.start_time, "period": self.schedule.period,
                "unit": self.schedule.unit, "schedule_delay": 0
            }},
            "last_updated_time": self.last_updated_time,
            "enabled_time": self.enabled_time,
            "description": self.description,
            "schema_version": SCHEMA_VERSION,
            "source_index": self.source_index,
            "target_index": self.target_index,
            "metadata_id": metadata_id,
            "page_size": self.page_size,
            "delay": self.delay,
            "continuous": self.continuous,
            "dimensions": dimensions,
            "metrics": metrics,
        })
    }
}

fn schedule(value: Option<&Value>, now_ms: i64) -> Result<Schedule, IndexError> {
    let Some(schedule) = value.filter(|value| !value.is_null()) else {
        return Err(invalid("Rollup schedule is null"));
    };
    let Some(interval) = schedule.get("interval") else {
        return Err(invalid(
            "Edgewit supports only an interval schedule for rollup jobs, not cron",
        ));
    };
    let unit = interval
        .get("unit")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if !["MILLIS", "SECONDS", "MINUTES", "HOURS", "DAYS"]
        .contains(&unit.to_ascii_uppercase().as_str())
    {
        return Err(invalid(format!(
            "No enum constant java.time.temporal.ChronoUnit.{}",
            unit.to_ascii_uppercase()
        )));
    }
    let period = interval
        .get("period")
        .and_then(Value::as_u64)
        .filter(|period| *period > 0)
        .ok_or_else(|| invalid("Rollup schedule period must be a positive integer"))?;
    Ok(Schedule {
        start_time: interval
            .get("start_time")
            .and_then(Value::as_i64)
            .unwrap_or(now_ms),
        period,
        unit,
    })
}

fn dimensions(value: Option<&Value>) -> Result<Vec<Dimension>, IndexError> {
    let items = value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut dimensions = Vec::with_capacity(items.len());
    for item in items {
        let Some((kind, body)) = item.as_object().and_then(|map| map.iter().next()) else {
            return Err(invalid("Invalid dimension in Rollup"));
        };
        if !["date_histogram", "terms", "histogram"].contains(&kind.as_str()) {
            return Err(invalid(format!(
                "Invalid dimension type [{kind}] found in dimensions"
            )));
        }
        let source_field = body
            .get("source_field")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("Rollup {kind} dimension needs a source_field")))?
            .to_owned();
        dimensions.push(match kind.as_str() {
            "date_histogram" => date_histogram(source_field, body)?,
            "terms" => Dimension::Terms { source_field },
            _ => Dimension::Histogram {
                source_field,
                interval: body
                    .get("interval")
                    .and_then(Value::as_f64)
                    .filter(|interval| *interval > 0.0)
                    .ok_or_else(|| {
                        invalid("Rollup histogram interval must be a positive number")
                    })?,
            },
        });
    }
    let dates = dimensions
        .iter()
        .filter(|dimension| matches!(dimension, Dimension::DateHistogram { .. }))
        .count();
    if dates != 1 {
        return Err(invalid(
            "Must specify precisely one date histogram dimension",
        ));
    }
    Ok(dimensions)
}

fn date_histogram(source_field: String, body: &Value) -> Result<Dimension, IndexError> {
    let (interval_kind, interval) = ["fixed_interval", "calendar_interval"]
        .into_iter()
        .find_map(|kind| Some((kind, body.get(kind)?.as_str()?.to_owned())))
        .ok_or_else(|| invalid("Must specify a fixed or calendar interval"))?;
    if body
        .get("timezone")
        .and_then(Value::as_str)
        .is_some_and(|zone| !["UTC", "Z", "+00:00", "Etc/UTC"].contains(&zone))
    {
        return Err(invalid(
            "Edgewit supports rollup date histograms in UTC only",
        ));
    }
    let interval_ms = if interval_kind == "fixed_interval" {
        fixed_ms(&interval)
    } else {
        calendar_ms(&interval)
    }
    .ok_or_else(|| {
        invalid(format!(
            "Edgewit does not support the rollup {interval_kind} [{interval}]; use a fixed width up to 1w"
        ))
    })?;
    Ok(Dimension::DateHistogram {
        source_field,
        interval_kind: interval_kind.to_owned(),
        interval,
        interval_ms,
    })
}

/// A `fixed_interval` such as `90s` or `1h` in milliseconds.
pub(crate) fn fixed_ms(text: &str) -> Option<i64> {
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (digits, unit) = text.split_at(split);
    let n: i64 = digits.parse().ok().filter(|n| *n > 0)?;
    let unit: i64 = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    n.checked_mul(unit)
}

/// A `calendar_interval` of fixed length (minute to week) in milliseconds; months and longer are not supported.
pub(crate) fn calendar_ms(text: &str) -> Option<i64> {
    Some(match text {
        "1m" | "minute" => 60_000,
        "1h" | "hour" => 3_600_000,
        "1d" | "day" => 86_400_000,
        "1w" | "week" => 604_800_000,
        _ => return None,
    })
}

fn metrics(value: Option<&Value>) -> Result<Vec<MetricField>, IndexError> {
    let items = value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut fields = Vec::with_capacity(items.len());
    for item in items {
        let source_field = item
            .get("source_field")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("Rollup metric needs a source_field"))?
            .to_owned();
        let mut metrics = Vec::new();
        for metric in item
            .get("metrics")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            let name = metric
                .as_object()
                .and_then(|map| map.keys().next())
                .map_or("", String::as_str);
            metrics.push(Metric::named(name).ok_or_else(|| {
                invalid(format!("Invalid metric type [{name}] found in metrics"))
            })?);
        }
        if metrics.is_empty() {
            return Err(invalid(format!(
                "Must specify at least one metric to aggregate on for {source_field}"
            )));
        }
        fields.push(MetricField {
            source_field,
            metrics,
        });
    }
    Ok(fields)
}

#[cfg(test)]
mod tests;
