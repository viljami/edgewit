//! Index rollup jobs (ADR 0013, ADR 0393): OpenSearch's `_plugins/_rollup` job, its validation with the
//! index-management plugin's messages, and its rendering. A job summarises a source index into a target index, one
//! document per bucket of its dimensions, holding the bucket's metrics (`run`); `jobs` keeps the jobs and their state.
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/rollup-api/>

mod dimension;
pub mod jobs;
mod metric;
mod parse;
pub mod run;
mod schedule;
pub mod search;
mod target_settings;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) use self::parse::parts;
pub use self::{
    dimension::Dimension,
    metric::{Metric, MetricField},
    schedule::Schedule,
};
use crate::error::IndexError;

/// What OpenSearch 3.10.1 reports as a job's `schema_version`.
pub const SCHEMA_VERSION: u64 = 31;

/// The first release that reads every job of ADR 0393: a node from before it knows neither months nor time zones.
pub const SINCE: (u64, u64) = (25, 0);
/// The first release that keeps distinct counts.
const SKETCHES_SINCE: (u64, u64) = (25, 1);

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
    /// What the target is created with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_index_settings: Option<target_settings::Settings>,
    /// The `metadata_id` that the body gave; the state has the job's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_id: Option<String>,
    pub page_size: u64,
    /// Milliseconds a continuous job waits after a bucket ends before it rolls the bucket up.
    pub delay: Option<i64>,
    pub continuous: bool,
    pub dimensions: Vec<Dimension>,
    pub metrics: Vec<MetricField>,
    /// The terms dimension whose value routes a document of the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_field: Option<String>,
    /// The backend roles of who wrote it. None while security was off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owners: Option<Vec<String>>,
}

fn invalid(reason: impl Into<String>) -> IndexError {
    IndexError::illegal_argument(reason)
}

impl Job {
    /// The first release that can read the job; none when each can.
    #[must_use]
    pub fn since(&self) -> Option<(u64, u64)> {
        let mut metrics = self.metrics.iter();
        if metrics.any(|field| field.threshold().is_some()) {
            return Some(SKETCHES_SINCE);
        }
        (!self.is_plain()).then_some(SINCE)
    }

    fn is_plain(&self) -> bool {
        matches!(self.schedule, Schedule::Interval { delay: None, .. })
            && self.target_index_settings.is_none()
            && self.routing_field.is_none()
            && self.dimensions.iter().all(Dimension::is_plain)
    }

    /// The job as OpenSearch shows it under `rollup`, with `metadata_id` from its state.
    #[must_use]
    pub fn render(&self, metadata_id: Option<&str>) -> Value {
        let dimensions: Vec<Value> = self.dimensions.iter().map(Dimension::render).collect();
        let metrics: Vec<Value> = self.metrics.iter().map(MetricField::render).collect();
        let mut shown = json!({
            "rollup_id": self.id,
            "enabled": self.enabled,
            "schedule": self.schedule.render(),
            "last_updated_time": self.last_updated_time,
            "enabled_time": self.enabled_time,
            "description": self.description,
            "schema_version": SCHEMA_VERSION,
            "source_index": self.source_index,
            "target_index": self.target_index,
            "metadata_id": metadata_id.or(self.metadata_id.as_deref()),
            "page_size": self.page_size,
            "delay": self.delay,
            "continuous": self.continuous,
            "dimensions": dimensions,
            "metrics": metrics,
        });
        if let Some(settings) = &self.target_index_settings {
            shown["target_index_settings"] = target_settings::render(settings);
        }
        if let Some(field) = &self.routing_field {
            shown["routing_field"] = json!(field);
        }
        shown
    }

    /// What a new version of the job `other` may not change but does, by OpenSearch's names.
    #[must_use]
    pub fn changed(&self, other: &Self) -> Vec<&'static str> {
        let changes = [
            ("continuous", self.continuous != other.continuous),
            ("dimensions", self.dimensions != other.dimensions),
            ("metrics", self.metrics != other.metrics),
            ("source_index", self.source_index != other.source_index),
            ("target_index", self.target_index != other.target_index),
            ("routing_field", self.routing_field != other.routing_field),
        ];
        let new = changes.into_iter().filter(|(_, is_changed)| *is_changed);
        new.map(|(name, _)| name).collect()
    }
}

#[cfg(test)]
mod tests;
