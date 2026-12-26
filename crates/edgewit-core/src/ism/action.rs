//! The actions of a policy's states: what each holds, and how a policy shows it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{aliases::AliasChange, notification::Notification, shrink::Shrink};
use crate::units;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub timeout: Option<String>,
    pub retry: Retry,
    pub kind: ActionKind,
}

/// `retry`, with OpenSearch's defaults: 3 times, exponential backoff, 1 minute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retry {
    pub count: u64,
    pub backoff: String,
    pub delay: String,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            count: 3,
            backoff: "exponential".to_owned(),
            delay: "1m".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Rollover(Rollover),
    Delete,
    Snapshot(Snapshot),
    Close,
    Open,
    ReadOnly,
    ReadWrite,
    /// `number_of_replicas`.
    ReplicaCount(u32),
    /// `priority`.
    IndexPriority(u32),
    /// `max_num_segments`.
    ForceMerge(u32),
    /// What to add to and remove from the index's aliases.
    Alias(Vec<AliasChange>),
    Allocation(Allocation),
    Notification(Notification),
    /// `ism_rollup`: a rollup job without its source, id and schedule.
    Rollup(Value),
    /// `ism_transform`: a transform job without its source, id and schedule.
    Transform(Value),
    Shrink(Shrink),
}

/// The nodes that the index's shards may be on: `index.routing.allocation.*`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Allocation {
    pub require: BTreeMap<String, String>,
    pub include: BTreeMap<String, String>,
    pub exclude: BTreeMap<String, String>,
    /// Shown, but without an effect, as in the plugin: the action never waits for the shards to move.
    pub wait_for: bool,
}

impl ActionKind {
    /// The first release that can read it, when others may still run beside it.
    pub(crate) fn since(&self) -> Option<(u64, u64)> {
        match self {
            Self::Rollover(_) | Self::Delete | Self::Snapshot(_) => None,
            Self::Close
            | Self::Open
            | Self::ReadOnly
            | Self::ReadWrite
            | Self::ReplicaCount(_)
            | Self::IndexPriority(_)
            | Self::ForceMerge(_) => Some((7, 11)),
            Self::Alias(_)
            | Self::Allocation(_)
            | Self::Notification(_)
            | Self::Rollup(_)
            | Self::Transform(_)
            | Self::Shrink(_) => Some((23, 1)),
        }
    }

    /// OpenSearch's name of the action.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Rollover(_) => "rollover",
            Self::Delete => "delete",
            Self::Snapshot(_) => "snapshot",
            Self::Close => "close",
            Self::Open => "open",
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
            Self::ReplicaCount(_) => "replica_count",
            Self::IndexPriority(_) => "index_priority",
            Self::ForceMerge(_) => "force_merge",
            Self::Alias(_) => "alias",
            Self::Allocation(_) => "allocation",
            Self::Notification(_) => "notification",
            Self::Rollup(_) => "rollup",
            Self::Transform(_) => "transform",
            Self::Shrink(_) => "shrink",
        }
    }
}

/// The snapshot action: a snapshot of the index in `repository`, named by the mustache template `snapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub repository: String,
    pub snapshot: String,
}

/// The rollover action's conditions; one met is enough, none given always rolls over.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Rollover {
    pub min_size: Option<String>,
    pub min_doc_count: Option<u64>,
    pub min_index_age: Option<String>,
    pub min_primary_shard_size: Option<String>,
    pub copy_alias: bool,
}

impl Rollover {
    /// The conditions as `_rollover` takes them (`min_*` there is `max_*`: roll over once the index is that big).
    #[must_use]
    pub fn conditions(&self) -> Vec<crate::rollover::Condition> {
        use crate::rollover::Condition;
        let mut conditions = Vec::new();
        if let Some(text) = &self.min_index_age {
            conditions.push(Condition::MaxAge {
                text: text.clone(),
                ms: units::time_ms(text).unwrap_or(u64::MAX),
            });
        }
        if let Some(docs) = self.min_doc_count {
            conditions.push(Condition::MaxDocs(docs));
        }
        for (key, size) in [
            ("max_size", &self.min_size),
            ("max_primary_shard_size", &self.min_primary_shard_size),
        ] {
            if let Some(text) = size {
                conditions.push(Condition::MaxSize {
                    key: key.to_owned(),
                    text: text.clone(),
                    bytes: units::bytes(text).unwrap_or(u64::MAX),
                });
            }
        }
        conditions
    }
}

impl Action {
    /// OpenSearch's action name, as `explain` shows it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.kind.name()
    }

    pub(super) fn render(&self) -> Value {
        let mut out = Map::new();
        if let Some(timeout) = &self.timeout {
            out.insert("timeout".to_owned(), json!(timeout));
        }
        out.insert(
            "retry".to_owned(),
            json!({"count": self.retry.count, "backoff": self.retry.backoff, "delay": self.retry.delay}),
        );
        let body = match &self.kind {
            ActionKind::Delete
            | ActionKind::Close
            | ActionKind::Open
            | ActionKind::ReadOnly
            | ActionKind::ReadWrite => json!({}),
            ActionKind::ReplicaCount(replicas) => json!({"number_of_replicas": replicas}),
            ActionKind::IndexPriority(priority) => json!({"priority": priority}),
            ActionKind::ForceMerge(segments) => json!({"max_num_segments": segments}),
            ActionKind::Alias(changes) => {
                json!({"actions": changes.iter().map(AliasChange::render).collect::<Vec<_>>()})
            }
            ActionKind::Allocation(allocation) => json!({
                "require": allocation.require,
                "include": allocation.include,
                "exclude": allocation.exclude,
                "wait_for": allocation.wait_for,
            }),
            ActionKind::Notification(notification) => notification.render(),
            ActionKind::Rollup(rollup) => json!({"ism_rollup": rollup}),
            ActionKind::Transform(transform) => json!({"ism_transform": transform}),
            ActionKind::Shrink(shrink) => shrink.render(),
            ActionKind::Snapshot(snapshot) => {
                json!({"repository": snapshot.repository, "snapshot": snapshot.snapshot})
            }
            ActionKind::Rollover(rollover) => {
                let mut body = Map::new();
                let mut put = |key: &str, value: Option<Value>| {
                    if let Some(value) = value {
                        body.insert(key.to_owned(), value);
                    }
                };
                put("min_size", rollover.min_size.as_ref().map(|v| json!(v)));
                put("min_doc_count", rollover.min_doc_count.map(|v| json!(v)));
                put(
                    "min_index_age",
                    rollover.min_index_age.as_ref().map(|v| json!(v)),
                );
                put(
                    "min_primary_shard_size",
                    rollover.min_primary_shard_size.as_ref().map(|v| json!(v)),
                );
                put("copy_alias", Some(json!(rollover.copy_alias)));
                Value::Object(body)
            }
        };
        out.insert(self.name().to_owned(), body);
        Value::Object(out)
    }
}
