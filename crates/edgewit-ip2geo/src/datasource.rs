//! A datasource: where the manifest of a database is, how often it is read again, and what came of that. It is kept as
//! OpenSearch's plugin keeps it, in milliseconds since 1970.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Manifest;

/// A day in milliseconds.
const DAY: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    /// Its database is not here yet.
    Creating,
    Available,
    CreateFailed,
    Deleting,
}

impl State {
    /// Its name in answers.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Creating => "CREATING",
            Self::Available => "AVAILABLE",
            Self::CreateFailed => "CREATE_FAILED",
            Self::Deleting => "DELETING",
        }
    }
}

/// When the manifest is read again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    interval: Interval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Interval {
    start_time: i64,
    period: i64,
    unit: String,
}

impl Schedule {
    /// Every `days`, from `now` on.
    #[must_use]
    pub fn new(now: i64, days: i64) -> Self {
        Self {
            interval: Interval {
                start_time: now,
                period: days,
                unit: "Days".to_owned(),
            },
        }
    }

    #[must_use]
    pub fn days(&self) -> i64 {
        self.interval.period
    }

    /// The last time before or at `now` that it names, which is its start at first.
    fn last(&self, now: i64) -> i64 {
        let period = self.days().max(1).saturating_mul(DAY);
        let since = now.saturating_sub(self.interval.start_time).max(0);
        now - since % period
    }

    /// The first time after `now` that it names.
    #[must_use]
    pub fn next(&self, now: i64) -> i64 {
        let period = self.days().max(1).saturating_mul(DAY);
        self.last(now).saturating_add(period)
    }
}

/// What is known of the database that is here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Database {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at_in_epoch_millis: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_for_in_days: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<String>>,
}

/// When the manifest was read, and what came of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_succeeded_at_in_epoch_millis: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_processing_time_in_millis: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_failed_at_in_epoch_millis: Option<i64>,
    /// The database was still the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_skipped_at_in_epoch_millis: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Datasource {
    pub name: String,
    pub last_update_time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_time: Option<i64>,
    pub update_enabled: bool,
    pub user_schedule: Schedule,
    pub system_schedule: Schedule,
    pub task: String,
    pub endpoint: String,
    pub state: State,
    /// The index with the database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_index: Option<String>,
    /// All of its indices: one that is written or that is out of use is there too.
    pub indices: BTreeSet<String>,
    pub database: Database,
    pub update_stats: UpdateStats,
}

impl Datasource {
    /// A new one, whose database is still to be read.
    #[must_use]
    pub fn new(name: String, endpoint: String, days: i64, now: i64) -> Self {
        let schedule = Schedule::new(now, days);
        Self {
            name,
            last_update_time: now,
            enabled_time: None,
            update_enabled: false,
            user_schedule: schedule.clone(),
            system_schedule: schedule,
            task: "ALL".to_owned(),
            endpoint,
            state: State::Creating,
            current_index: None,
            indices: BTreeSet::new(),
            database: Database::default(),
            update_stats: UpdateStats::default(),
        }
    }

    /// Reads the manifest every `days` from `now` on.
    pub fn reschedule(&mut self, days: i64, now: i64) {
        self.user_schedule = Schedule::new(now, days);
        self.system_schedule = self.user_schedule.clone();
    }

    /// As an answer shows it at `now`.
    #[must_use]
    pub fn shown(&self, now: i64) -> Value {
        json!({
            "name": self.name, "state": self.state, "endpoint": self.endpoint,
            "update_interval_in_days": self.user_schedule.days(),
            "next_update_at_in_epoch_millis": self.user_schedule.next(now),
            "database": self.database, "update_stats": self.update_stats,
        })
    }

    /// When the manifest was last read, whether that brought a database or not.
    fn checked_at(&self) -> Option<i64> {
        let stats = &self.update_stats;
        stats
            .last_succeeded_at_in_epoch_millis
            .max(stats.last_skipped_at_in_epoch_millis)
    }

    /// Whether the manifest is to be read at `now`.
    #[must_use]
    pub fn is_due(&self, now: i64) -> bool {
        let tried = self.checked_at();
        let tried = tried.max(self.update_stats.last_failed_at_in_epoch_millis);
        match self.state {
            State::Creating => true,
            State::Available => {
                tried < Some(self.system_schedule.last(now)) && {
                    // The start is no time to read it: it was read just before.
                    self.system_schedule.last(now) > self.system_schedule.interval.start_time
                }
            }
            State::CreateFailed | State::Deleting => false,
        }
    }

    /// When the database is too old to be used; never without a value.
    #[must_use]
    pub fn expires_at(&self) -> Option<i64> {
        let days = self.database.valid_for_in_days?;
        Some(self.checked_at()?.saturating_add(days.saturating_mul(DAY)))
    }

    #[must_use]
    pub fn is_expired(&self, now: i64) -> bool {
        self.expires_at().is_some_and(|at| now > at)
    }

    /// Whether `manifest` names a database other than the one that is here, and none that is older.
    #[must_use]
    pub fn is_news(&self, manifest: &Manifest) -> bool {
        let is_older = self
            .database
            .updated_at_in_epoch_millis
            .is_some_and(|at| at > manifest.updated_at);
        !is_older && self.database.sha256_hash.as_ref() != Some(&manifest.sha256_hash)
    }

    /// Checks that a database with `fields` has all that this one has, which pipelines may use.
    ///
    /// # Errors
    ///
    /// One is missing.
    pub fn check(&self, fields: &[String]) -> Result<(), String> {
        let known = self.database.fields.as_deref().unwrap_or_default();
        if known.iter().all(|field| fields.contains(field)) {
            return Ok(());
        }
        Err(format!(
            "new fields [[{}]] does not contain all old fields [[{}]]",
            fields.join(", "),
            known.join(", ")
        ))
    }

    /// The manifest was read at `now`, and its database is the one that is here.
    pub fn skipped(&mut self, now: i64) {
        self.last_update_time = now;
        self.update_stats.last_skipped_at_in_epoch_millis = Some(now);
    }

    /// The database could not be read at `now`. One that is here stays.
    pub fn failed(&mut self, now: i64) {
        self.last_update_time = now;
        self.update_stats.last_failed_at_in_epoch_millis = Some(now);
        if self.state == State::Creating {
            self.state = State::CreateFailed;
        }
    }

    /// The database of `manifest` with `fields` is in `index` since `now`, after `took` milliseconds.
    pub fn succeeded(
        &mut self,
        index: &str,
        manifest: &Manifest,
        fields: &[String],
        (now, took): (i64, i64),
    ) {
        self.last_update_time = now;
        self.enabled_time = self.enabled_time.or(Some(now));
        self.update_enabled = true;
        self.state = State::Available;
        self.current_index = Some(index.to_owned());
        self.database = Database {
            provider: Some(manifest.provider.clone()),
            sha256_hash: Some(manifest.sha256_hash.clone()),
            updated_at_in_epoch_millis: Some(manifest.updated_at),
            valid_for_in_days: manifest.valid_for_in_days,
            fields: Some(fields.to_vec()),
        };
        self.update_stats.last_succeeded_at_in_epoch_millis = Some(now);
        self.update_stats.last_processing_time_in_millis = Some(took);
    }

    /// Its indices that are out of use.
    #[must_use]
    pub fn unused(&self) -> Vec<String> {
        let current = self.current_index.as_ref();
        let unused = self.indices.iter().filter(|index| Some(*index) != current);
        unused.cloned().collect()
    }
}

#[cfg(test)]
mod tests;
