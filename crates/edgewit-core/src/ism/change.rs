//! `POST _plugins/_ism/change_policy/{index}` and `POST _plugins/_ism/retry/{index}` (ADR 0307): what they ask, and
//! what they do to the entry of an index.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Policy,
    managed::Managed,
    parse::{invalid, invalid_field, misplaced},
    run::message,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
    search::{given, params::text},
};

/// Another policy that an index goes to, or a newer version of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub policy_id: String,
    /// The state it goes to; without one it stays in the state of the same name.
    pub state: Option<String>,
    /// Whether the current state does the same in both policies, so that the change need not wait for its last action.
    pub is_safe: bool,
    /// Who asked for the change: the policy's jobs then have this user's permissions.
    pub user: Option<Value>,
}

/// What a request asks.
#[derive(Debug, PartialEq)]
pub struct Request {
    pub change: Change,
    /// Only the indices in one of these states change; all of them when it is empty.
    pub include: Vec<String>,
}

pub(super) fn tree(body: &[u8]) -> Result<Node, IndexError> {
    let not_json = |why| IndexError::of(ErrorKind::JsonParseException, why);
    let body = str::from_utf8(body).map_err(|why| not_json(why.to_string()))?;
    json_tree::parse_repeated(body).map_err(not_json)
}

impl Request {
    /// Parses the body of a request by `user`.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a missing body, for no `policy_id`, and for a field or a value that it does not take.
    pub fn parse(body: &[u8], user: Option<Value>) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let (mut policy_id, mut state, mut include) = (None, None, Vec::new());
        let body = tree(body)?;
        for field in fields(&body)? {
            let value = &field.value;
            match field.name.as_str() {
                "policy_id" => policy_id = Some(text(value)?),
                "state" if matches!(value.kind, Kind::Null) => state = None,
                "state" => state = Some(text(value)?),
                "include" => {
                    let Kind::Array(filters) = &value.kind else {
                        return Err(misplaced("START_ARRAY", value));
                    };
                    include = filters.iter().map(state_of).collect::<Result<_, _>>()?;
                }
                // OpenSearch reads both and goes by what it finds itself.
                "is_safe" => drop(given::flag(value)?),
                "user" => {}
                key => return Err(invalid_field(key, "ChangePolicy")),
            }
        }
        let policy_id = policy_id.ok_or_else(|| invalid("ChangePolicy policy id is null"))?;
        let change = Change {
            policy_id,
            state,
            is_safe: false,
            user,
        };
        Ok(Self { change, include })
    }

    /// Notes the change to `policy` in the entry of an index; it happens when ISM runs. Answers whether the index was
    /// asked for, or why it cannot change.
    pub(super) fn note(
        &self,
        policy: &Policy,
        managed: Option<&mut Managed>,
    ) -> Result<bool, &'static str> {
        let managed = managed.ok_or("This index is not being managed")?;
        if managed.transition_to.is_some() {
            return Err("Cannot change policy while transitioning to new state");
        }
        let state = managed.state.as_ref().map(|state| &state.name);
        if !self.include.is_empty() && state.is_some_and(|state| !self.include.contains(state)) {
            return Ok(false);
        }
        let mut change = self.change.clone();
        change.is_safe = change.does_the_same(managed, policy);
        managed.change = Some(change);
        Ok(true)
    }
}

pub(super) fn fields(node: &Node) -> Result<&[json_tree::Field], IndexError> {
    node.fields().ok_or_else(|| misplaced("START_OBJECT", node))
}

/// The state that a filter of `include` names. The plugin passes over its other fields.
fn state_of(filter: &Node) -> Result<String, IndexError> {
    let state = fields(filter)?.iter().find(|field| field.name == "state");
    let state = state.ok_or_else(|| invalid("Must include a state when using include filter"))?;
    text(&state.value)
}

impl Change {
    /// Whether the state that `managed` is in has the same kinds of actions in the new `policy`.
    pub(super) fn does_the_same(&self, managed: &Managed, policy: &Policy) -> bool {
        let (Some(old), Some(state), None) = (&managed.policy, &managed.state, &self.state) else {
            return false;
        };
        let actions = |policy: &Policy| {
            let actions = &policy.state(&state.name)?.actions;
            Some(actions.iter().map(super::Action::name).collect::<Vec<_>>())
        };
        actions(old).is_some_and(|names| actions(policy) == Some(names))
    }
}

/// The state that the body of a retry names, if any.
///
/// # Errors
///
/// `json_parse_exception` for a body that is no JSON, `parsing_exception` for one that is no object, and an error for a
/// `state` that is no text.
pub fn start_state(body: &[u8]) -> Result<Option<String>, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let body = tree(body)?;
    let given = fields(&body)?.iter().find(|field| field.name == "state");
    match given.map(|field| &field.value) {
        Some(value) if !matches!(value.kind, Kind::Null) => match value.as_str() {
            Some(state) => Ok(Some(state.to_owned())),
            None => Err(misplaced("VALUE_STRING", value)),
        },
        _ => Ok(None),
    }
}

/// Lets the failed policy of an index go on, from the start of `state` if one is given.
pub(super) fn retry(
    managed: Option<&mut Managed>,
    state: Option<&str>,
) -> Result<bool, &'static str> {
    let managed = managed.ok_or("This index is not being managed.")?;
    if !managed.failed {
        return Err(if managed.info.is_empty() {
            "This index has no metadata information"
        } else {
            "This index is not in failed state."
        });
    }
    managed.failed = false;
    managed.consumed_retries = 0;
    managed.last_retry_time = None;
    managed.transition_to = state.map(str::to_owned);
    managed.step = None;
    if let Some(action) = &mut managed.action {
        action.failed = false;
        action.start_time = None;
    }
    let text = json!("Pending retry of failed managed index");
    managed.info.insert("message".to_owned(), text);
    Ok(true)
}

/// Whether the index goes to its new policy before `action`, the next one of its state.
pub(super) fn is_due(managed: &Managed, has_action: bool) -> bool {
    let change = managed.change.as_ref();
    change.is_some_and(|change| change.is_safe || !has_action)
}

/// Fails the policy of an index: `why` is what `explain` shows.
pub(super) fn fail(managed: &mut Managed, why: &str) {
    managed.failed = true;
    managed.info = message(why);
}

#[cfg(test)]
mod tests;
