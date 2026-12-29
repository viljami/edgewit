//! The history of what policies did (ADR 0461): a document for each step of an index, in a hidden index that is rolled over and
//! in the end deleted.

use std::{
    sync::{PoisonError, RwLock},
    time::Duration,
};

use serde_json::{Value, json};

use super::managed::Managed;
use crate::{date_render, units};

/// The alias that the newest index of the history has.
pub const WRITE: &str = ".opendistro-ism-managed-index-history-write";
/// What all its indices start with.
pub const PREFIX: &str = ".opendistro-ism-managed-index-history-";

pub const ENABLED: &str = "plugins.index_state_management.history.enabled";
/// How many documents an index of it has, and how old it is, when it is rolled over.
pub const MOST: &str = "plugins.index_state_management.history.max_docs";
pub const OLDEST: &str = "plugins.index_state_management.history.max_age";
/// How often that is looked at.
pub const EVERY: &str = "plugins.index_state_management.history.rollover_check_period";
/// How long an index of it is kept.
pub const KEPT: &str = "plugins.index_state_management.history.rollover_retention_period";
pub const SHARDS: &str = "plugins.index_state_management.history.number_of_shards";
pub const REPLICAS: &str = "plugins.index_state_management.history.number_of_replicas";

/// What the settings say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub enabled: bool,
    pub most: u64,
    pub oldest: Duration,
    pub every: Duration,
    pub kept: Duration,
    /// These two are what somebody set: an index cannot be made with every number.
    pub shards: i32,
    pub replicas: i32,
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Those of OpenSearch.
const DEFAULT: Rules = Rules {
    enabled: true,
    most: 2_500_000,
    oldest: DAY,
    every: Duration::from_secs(8 * 60 * 60),
    kept: DAY.saturating_mul(30),
    shards: 1,
    replicas: 1,
};

/// Those of this node, as `PUT _cluster/settings` last set them.
static NODE: RwLock<Rules> = RwLock::new(DEFAULT);

impl Rules {
    /// Those where the setting of a name has this `value`.
    #[must_use]
    pub fn of(value: impl Fn(&str) -> String) -> Self {
        let time = |name, default| {
            let read = units::time_value(name, &value(name));
            read.ok().flatten().unwrap_or(default)
        };
        Self {
            enabled: value(ENABLED) != "false",
            most: value(MOST).parse().unwrap_or(DEFAULT.most),
            oldest: time(OLDEST, DEFAULT.oldest),
            every: time(EVERY, DEFAULT.every),
            kept: time(KEPT, DEFAULT.kept),
            shards: value(SHARDS).parse().unwrap_or(DEFAULT.shards),
            replicas: value(REPLICAS).parse().unwrap_or(DEFAULT.replicas),
        }
    }
}

/// Sets this node's.
pub fn set(rules: Rules) {
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = rules;
}

/// This node's.
#[must_use]
pub fn get() -> Rules {
    *NODE.read().unwrap_or_else(PoisonError::into_inner)
}

/// Where the documents go.
pub trait History {
    /// Keeps `steps`, each a document.
    ///
    /// # Errors
    ///
    /// Why they are not kept.
    fn keep(&self, steps: &[Value]) -> Result<(), String>;
}

/// The document about the index `name` that is `now` where `managed` says. None while it waits for a condition: that is no
/// news.
pub(super) fn document(name: &str, managed: &Managed, now: i64) -> Option<Value> {
    let waits = |status: &str| matches!(status, "condition_not_met" | "starting");
    if managed
        .step
        .as_ref()
        .is_some_and(|step| waits(&step.status))
    {
        return None;
    }
    let mut shown = managed.explain(name, false);
    let fields = shown.as_object_mut()?;
    fields.retain(|name, _| name != "enabled" && !name.starts_with("index."));
    fields.insert("history_timestamp".to_owned(), json!(now));
    Some(json!({"managed_index_meta_data": shown}))
}

/// The name of the index that begins at `now`.
#[must_use]
pub fn index_at(now: i64) -> String {
    format!("{PREFIX}{}-1", date_render::render("yyyy.MM.dd", now))
}

/// The settings and mappings of its indices, those of OpenSearch.
#[must_use]
pub fn index(rules: &Rules) -> Value {
    let word = json!({"type": "keyword"});
    let text = json!({"type": "text", "fields": {"raw": {"type": "keyword"}}});
    let time = json!({"type": "date", "format": "strict_date_time||epoch_millis"});
    let (yes, whole) = (json!({"type": "boolean"}), json!({"type": "integer"}));
    let any = json!({"type": "object", "enabled": false});
    json!({
        "settings": {"index": {
            "hidden": true,
            "number_of_shards": rules.shards,
            "number_of_replicas": rules.replicas,
        }},
        "mappings": {
            "dynamic": "strict",
            "_meta": {"schema_version": 7},
            "properties": {"managed_index_meta_data": {"properties": {
                "index": text,
                "index_uuid": word,
                "index_creation_date": time,
                "policy_id": text,
                "policy_seq_no": {"type": "long"},
                "policy_primary_term": {"type": "long"},
                "policy_completed": yes,
                "rolled_over": yes,
                "rolled_over_index_name": word,
                "transition_to": word,
                "state": {"properties": {"name": text, "start_time": time}},
                "action": {"properties": {
                    "name": word,
                    "start_time": time,
                    "index": whole,
                    "failed": yes,
                    "consumed_retries": whole,
                    "last_retry_time": time,
                    "action_properties": {"properties": {
                        "max_num_segments": whole,
                        "snapshot_name": text,
                        "rollup_id": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
                        "has_rollup_failed": yes,
                        "was_read_only": yes,
                        "shrink_action_properties": any,
                        "transform_action_properties": any,
                    }},
                }},
                "step": {"properties": {"name": word, "start_time": time, "step_status": word}},
                "retry_info": {"properties": {"failed": yes, "consumed_retries": whole}},
                "info": any,
                "history_timestamp": time,
            }}},
        },
    })
}

#[cfg(test)]
mod tests;
