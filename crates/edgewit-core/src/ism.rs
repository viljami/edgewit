//! Index State Management (T-151, ADR 0016): OpenSearch's `_plugins/_ism` policies, parsed and checked with the
//! index-management plugin's messages, and rendered as it renders them. A policy moves each index it manages through
//! states; a state runs its actions, then follows the first transition whose condition is met. `store` keeps the
//! policies and the managed indices; `run` steps them.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/policies/>

mod actions;
pub mod budget;
pub mod force_merge;
pub mod indices;
pub mod managed;
mod parse;
pub mod run;
mod snapshot;
pub mod store;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use self::parse::{array, invalid, invalid_field, object, parse_state, parse_template};
use crate::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    units,
};

/// What OpenSearch 3.10.1 reports as a policy's `schema_version` on `GET`; a `PUT` answers 1.
pub const SCHEMA_VERSION: u64 = 31;

/// The fields a policy may have.
const POLICY_FIELDS: &[&str] = &[
    "policy_id",
    "description",
    "last_updated_time",
    "schema_version",
    "error_notification",
    "default_state",
    "states",
    "ism_template",
    "user",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub id: String,
    pub description: String,
    pub last_updated_time: i64,
    pub default_state: String,
    pub states: Vec<State>,
    /// `None` renders as `null`.
    pub ism_template: Option<Vec<IsmTemplate>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    pub actions: Vec<Action>,
    pub transitions: Vec<Transition>,
}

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
}

/// The release that brought the actions of ADR 0152.
pub const SINCE: (u64, u64) = (7, 11);

impl ActionKind {
    /// Whether releases before [`SINCE`] cannot read it.
    pub(crate) fn is_new(&self) -> bool {
        !matches!(self, Self::Rollover(_) | Self::Delete | Self::Snapshot(_))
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub state_name: String,
    pub conditions: Option<Condition>,
}

/// A transition's condition. `Always` is an empty `conditions` object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Always,
    MinIndexAge(String),
    MinDocCount(u64),
    MinSize(String),
    MinRolloverAge(String),
    /// Edgewit's: the indices of the policy take more than this, and this index is the oldest of them, or old enough
    /// that those after it alone take more (ADR 0158).
    MaxTotalSize(String),
    /// Edgewit's: a disk with a copy of the index has less than this free, a size or a percentage, and the older
    /// indices of the policy do not make up for it (ADR 0158).
    MinFreeDisk(String),
}

impl Condition {
    /// Its name in a policy, when releases before [`budget::SINCE`] cannot read it.
    pub(crate) fn budget(&self) -> Option<&'static str> {
        match self {
            Self::MaxTotalSize(_) => Some("max_total_size"),
            Self::MinFreeDisk(_) => Some("min_free_disk"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IsmTemplate {
    pub index_patterns: Vec<String>,
    pub priority: i64,
    pub last_updated_time: i64,
}

impl IsmTemplate {
    #[must_use]
    pub fn matches(&self, index: &str) -> bool {
        !index.starts_with('.')
            && self
                .index_patterns
                .iter()
                .any(|pattern| glob_matches(pattern, index))
    }
}

impl Policy {
    /// Parses a `PUT /_plugins/_ism/policies/{id}` body as of `now_ms`.
    ///
    /// # Errors
    ///
    /// `json_parse_exception` for a body that is not JSON, `illegal_argument_exception` with the plugin's message for
    /// a refused policy, and Edgewit's for an action it does not run (ADR 0016).
    pub fn parse(id: &str, body: &[u8], now_ms: i64) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let value: Value = serde_json::from_slice(body)
            .map_err(|err| IndexError::of(ErrorKind::JsonParseException, format!("{err}")))?;
        let empty = Map::new();
        let policy = object(value.get("policy"), &empty);
        if let Some(key) = policy
            .keys()
            .find(|key| !POLICY_FIELDS.contains(&key.as_str()))
        {
            return Err(invalid_field(key, "Policy"));
        }
        let text = |key: &str| policy.get(key).and_then(Value::as_str).map(str::to_owned);
        let description = text("description").ok_or_else(|| invalid("description is null"))?;
        let default_state =
            text("default_state").ok_or_else(|| invalid("default_state is null"))?;
        let states = array(policy.get("states"))
            .iter()
            .map(parse_state)
            .collect::<Result<Vec<_>, _>>()?;
        let ism_template = match policy.get("ism_template") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                array(Some(value))
                    .iter()
                    .map(|item| parse_template(item, now_ms))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        let parsed = Self {
            id: id.to_owned(),
            description,
            last_updated_time: now_ms,
            default_state,
            states,
            ism_template,
        };
        parsed.check()?;
        Ok(parsed)
    }

    fn check(&self) -> Result<(), IndexError> {
        let mut names: Vec<&str> = self
            .states
            .iter()
            .map(|state| state.name.as_str())
            .collect();
        if self.state(&self.default_state).is_none() {
            return Err(invalid("Policy must have a valid default state"));
        }
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(invalid("Policy cannot have duplicate state names"));
        }
        for state in &self.states {
            for transition in &state.transitions {
                if self.state(&transition.state_name).is_none() {
                    return Err(invalid(format!(
                        "Policy contains a transition in state={} pointing to a nonexistent state={}",
                        state.name, transition.state_name
                    )));
                }
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn state(&self, name: &str) -> Option<&State> {
        self.states.iter().find(|state| state.name == name)
    }

    /// The `policy` object, with `schema_version` as given (1 in a `PUT` answer, [`SCHEMA_VERSION`] elsewhere).
    #[must_use]
    pub fn render(&self, schema_version: u64) -> Value {
        json!({
            "policy_id": self.id,
            "description": self.description,
            "last_updated_time": self.last_updated_time,
            "schema_version": schema_version,
            "error_notification": null,
            "default_state": self.default_state,
            "states": self.states.iter().map(State::render).collect::<Vec<_>>(),
            "ism_template": self.ism_template.as_ref().map(|templates| {
                templates
                    .iter()
                    .map(|template| json!({
                        "index_patterns": template.index_patterns,
                        "priority": template.priority,
                        "last_updated_time": template.last_updated_time,
                    }))
                    .collect::<Vec<_>>()
            }),
        })
    }
}

impl State {
    fn render(&self) -> Value {
        json!({
            "name": self.name,
            "actions": self.actions.iter().map(Action::render).collect::<Vec<_>>(),
            "transitions": self.transitions.iter().map(Transition::render).collect::<Vec<_>>(),
        })
    }
}

impl Action {
    /// OpenSearch's action name, as `explain` shows it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.kind.name()
    }

    fn render(&self) -> Value {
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

impl Transition {
    /// Whether its condition is about the index's documents or size.
    fn counts(&self) -> bool {
        matches!(
            self.conditions,
            Some(Condition::MinDocCount(_) | Condition::MinSize(_))
        )
    }

    fn render(&self) -> Value {
        let mut out = json!({"state_name": self.state_name});
        if let Some(condition) = &self.conditions {
            out["conditions"] = match condition {
                Condition::Always => json!({}),
                Condition::MinIndexAge(text) => json!({"min_index_age": text}),
                Condition::MinDocCount(docs) => json!({"min_doc_count": docs}),
                Condition::MinSize(text) => json!({"min_size": text}),
                Condition::MinRolloverAge(text) => json!({"min_rollover_age": text}),
                Condition::MaxTotalSize(text) => json!({"max_total_size": text}),
                Condition::MinFreeDisk(text) => json!({"min_free_disk": text}),
            };
        }
        out
    }
}

#[cfg(test)]
mod tests;
