//! Index State Management (T-151, ADR 0016): OpenSearch's `_plugins/_ism` policies, parsed and checked with the
//! index-management plugin's messages, and rendered as it renders them. A policy moves each index it manages through
//! states; a state runs its actions, then follows the first transition whose condition is met. `store` keeps the
//! policies and the managed indices; `run` steps them.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/policies/>

mod action;
mod actions;
pub mod aliases;
pub mod budget;
pub mod calls;
pub mod change;
pub mod condition;
pub mod filter;
pub mod force_merge;
pub mod history;
pub mod indices;
mod jobs;
pub mod managed;
pub mod notification;
mod parse;
pub mod rollover;
pub mod rules;
pub mod run;
mod script;
mod shrink;
mod snapshot;
pub mod store;

use serde::{Deserialize, Serialize, de::IgnoredAny};
use serde_json::{Map, Value, json};

pub use self::action::{Action, ActionKind, Allocation, Retry, Snapshot};
pub use self::condition::Condition;
use self::notification::Notification;
use self::parse::{
    array, field, invalid, invalid_field, list, misplaced, object, parse_error_notification,
    parse_state, parse_template,
};
pub use self::rollover::Rollover;
use crate::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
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
    /// Who is told when an action has failed for good.
    pub error_notification: Option<Notification>,
    /// Who wrote the policy: rollup and transform jobs that it makes have this user's permissions.
    pub user: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    pub actions: Vec<Action>,
    pub transitions: Vec<Transition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub state_name: String,
    pub conditions: Option<Condition>,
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
        serde_json::from_slice::<IgnoredAny>(body)
            .map_err(|err| IndexError::of(ErrorKind::JsonParseException, err.to_string()))?;
        let body = str::from_utf8(body).unwrap_or_default();
        let tree = json_tree::parse_repeated(body)
            .map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))?;
        match field(&tree, "policy") {
            Some(policy) if policy.fields().is_some() => Self::read(id, policy, now_ms),
            _ => Err(invalid("description is null")),
        }
    }

    /// Reads the object `node`, a policy, as of `now_ms`.
    fn read(id: &str, node: &Node, now_ms: i64) -> Result<Self, IndexError> {
        if node.fields().is_none() {
            return Err(misplaced("START_OBJECT", node));
        }
        let value = node.to_value();
        let empty = Map::new();
        let policy = object(Some(&value), &empty);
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
        let states = match field(node, "states") {
            Some(states) => list(states)?,
            None => &[],
        };
        let states = states.iter().map(parse_state);
        let states = states.collect::<Result<Vec<_>, _>>()?;
        let ism_template = match policy.get("ism_template") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                array(Some(value))
                    .iter()
                    .map(|item| parse_template(item, now_ms))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        let error_notification = field(node, "error_notification")
            .filter(|given| !matches!(given.kind, Kind::Null))
            .map(parse_error_notification)
            .transpose()?;
        let parsed = Self {
            id: id.to_owned(),
            description,
            last_updated_time: now_ms,
            default_state,
            states,
            ism_template,
            error_notification,
            user: None,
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
            "error_notification": self.error_notification.as_ref().map(Notification::render),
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
            out["conditions"] = condition.render();
        }
        out
    }
}

#[cfg(test)]
mod tests;
