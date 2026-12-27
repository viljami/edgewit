//! Parsing an ISM policy's parts, with the index-management plugin's messages (ADR 0016).

mod bodies;
mod condition;
mod fields;
mod shrink;

use serde_json::{Map, Value};

pub(super) use self::bodies::{list, misplaced};
use self::fields::nothing;
use super::{
    Action, ActionKind, IsmTemplate, Retry, Rollover, Snapshot, State, Transition, budget,
    notification::Notification,
};
use crate::{
    error::IndexError,
    if_match,
    json_tree::{Kind, Node},
    search::{given, params::text},
    units,
};

/// The actions OpenSearch knows but Edgewit does not run.
const UNSUPPORTED_ACTIONS: &[&str] =
    &["convert_index_to_remote", "stop_replication", "search_only"];

pub(super) fn invalid(reason: impl Into<String>) -> IndexError {
    IndexError::illegal_argument(reason)
}

pub(super) fn invalid_field(key: &str, of: &str) -> IndexError {
    invalid(format!("Invalid field: [{key}] found in {of}."))
}

/// The time `node`, a text or a number, as given.
pub(super) fn time(key: &str, node: &Node) -> Result<String, IndexError> {
    let text = text(node)?;
    if units::given_ms(&text).is_none() {
        return Err(invalid(format!(
            "failed to parse setting [{key}] with value [{text}] as a time value: unit is missing or unrecognized"
        )));
    }
    Ok(text)
}

/// The size `node` as given; for one of nothing the error `refusal`.
pub(super) fn size(key: &str, node: &Node, refusal: &str) -> Result<String, IndexError> {
    let text = text(node)?;
    // OpenSearch reads these two without a unit.
    let bytes = match text.trim() {
        "0" | "-1" => Some(0),
        text => units::bytes(text),
    };
    match bytes {
        Some(0) => Err(invalid(refusal)),
        Some(_) => Ok(text),
        None => Err(IndexError::parse(format!(
            "failed to parse setting [{key}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        ))),
    }
}

/// A whole number as `longValue` reads one, or the error `less` for one below `least`.
pub(super) fn count(node: &Node, least: u64, less: &str) -> Result<u64, IndexError> {
    let number = match node.kind {
        Kind::Number(_) | Kind::String(_) => if_match::long(&node.to_value())?,
        // Refused with the name of its token.
        _ => i64::from(given::int(node)?),
    };
    let number = u64::try_from(number).ok();
    number
        .filter(|number| *number >= least)
        .ok_or_else(|| invalid(less))
}

pub(super) fn object<'a>(
    value: Option<&'a Value>,
    empty: &'a Map<String, Value>,
) -> &'a Map<String, Value> {
    value.and_then(Value::as_object).unwrap_or(empty)
}

pub(super) fn array(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.clone(),
        Some(Value::Null) | None => Vec::new(),
        Some(item) => vec![item.clone()],
    }
}

/// The value of the field `name` of an object.
pub(super) fn field<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
    let field = node.fields()?.iter().find(|field| field.name == name)?;
    Some(&field.value)
}

pub(super) fn parse_state(node: &Node) -> Result<State, IndexError> {
    let (mut name, mut actions, mut transitions) = (None, Vec::new(), Vec::new());
    for field in bodies::object(node)? {
        let value = &field.value;
        match field.name.as_str() {
            "name" => name = Some(text(value)?),
            "actions" => {
                let given = bodies::list(value)?.iter().map(parse_action);
                actions = given.collect::<Result<_, _>>()?;
            }
            "transitions" => {
                let given = bodies::list(value)?.iter().map(parse_transition);
                transitions = given.collect::<Result<_, _>>()?;
            }
            key => return Err(invalid_field(key, "State")),
        }
    }
    Ok(State {
        name: name.ok_or_else(|| invalid("State name is null"))?,
        actions,
        transitions,
    })
}

pub(super) fn parse_action(action: &Node) -> Result<Action, IndexError> {
    let (mut timeout, mut retry, mut kind) = (None, Retry::default(), None);
    for field in bodies::object(action)? {
        let (key, node) = (&field.name, &field.value);
        kind = Some(match key.as_str() {
            "timeout" => {
                timeout = Some(parse_timeout(node)?);
                continue;
            }
            "retry" => {
                retry = parse_retry(node)?;
                continue;
            }
            "delete" => nothing(node, ActionKind::Delete)?,
            "close" => nothing(node, ActionKind::Close)?,
            "open" => nothing(node, ActionKind::Open)?,
            "read_only" => nothing(node, ActionKind::ReadOnly)?,
            "read_write" => nothing(node, ActionKind::ReadWrite)?,
            "replica_count" => ActionKind::ReplicaCount(fields::REPLICAS.parse(node)?),
            "index_priority" => ActionKind::IndexPriority(fields::PRIORITY.parse(node)?),
            "force_merge" => ActionKind::ForceMerge(fields::SEGMENTS.parse(node)?),
            "rollover" => ActionKind::Rollover(parse_rollover(node)?),
            "snapshot" => ActionKind::Snapshot(parse_snapshot(node)?),
            "alias" => bodies::alias(node)?,
            "allocation" => bodies::allocation(node)?,
            "notification" => bodies::notification(node)?,
            "rollup" => bodies::rollup(node)?,
            "transform" => bodies::transform(node)?,
            "shrink" => shrink::read(node)?,
            name if UNSUPPORTED_ACTIONS.contains(&name) => {
                return Err(invalid(format!(
                    "Edgewit does not run the ISM action [{name}]"
                )));
            }
            _ => return Err(invalid_field(key, "Actions")),
        });
    }
    Ok(Action {
        timeout,
        retry,
        kind: kind.ok_or_else(|| invalid("Action inside state is null"))?,
    })
}

fn parse_timeout(node: &Node) -> Result<String, IndexError> {
    if !matches!(node.kind, Kind::String(_)) {
        let found = node.token();
        return Err(invalid(format!(
            "Invalid token: [{found}] for ActionTimeout"
        )));
    }
    time("timeout", node)
}

fn parse_snapshot(node: &Node) -> Result<Snapshot, IndexError> {
    let (mut repository, mut snapshot) = (None, None);
    for field in bodies::object(node)? {
        match field.name.as_str() {
            "repository" => repository = Some(text(&field.value)?),
            "snapshot" => snapshot = Some(text(&field.value)?),
            key => return Err(invalid_field(key, "SnapshotAction")),
        }
    }
    let missing = |name| invalid(format!("SnapshotAction {name} must be specified"));
    Ok(Snapshot {
        repository: repository.ok_or_else(|| missing("repository"))?,
        snapshot: snapshot.ok_or_else(|| missing("snapshot"))?,
    })
}

/// Reads `retry`. OpenSearch passes over names that it does not know; here they are refused.
fn parse_retry(node: &Node) -> Result<Retry, IndexError> {
    let mut retry = Retry::default();
    let mut times = None;
    for field in bodies::object(node)? {
        let value = &field.value;
        match field.name.as_str() {
            "count" => {
                let less = "Count for ActionRetry must be a non-negative number";
                times = Some(count(value, 0, less)?);
            }
            "backoff" => retry.backoff = backoff(&text(value)?)?,
            "delay" => retry.delay = time("delay", value)?,
            key => return Err(invalid_field(key, "ActionRetry")),
        }
    }
    retry.count = times.ok_or_else(|| invalid("ActionRetry count is null"))?;
    Ok(retry)
}

fn backoff(text: &str) -> Result<String, IndexError> {
    let name = text.to_ascii_lowercase();
    if ["exponential", "constant", "linear"].contains(&name.as_str()) {
        return Ok(name);
    }
    Err(invalid(format!(
        "No enum constant org.opensearch.indexmanagement.spi.indexstatemanagement.model.ActionRetry.Backoff.{}",
        text.to_uppercase()
    )))
}

fn parse_rollover(node: &Node) -> Result<Rollover, IndexError> {
    let mut rollover = Rollover::default();
    for field in bodies::object(node)? {
        let (key, value) = (field.name.as_str(), &field.value);
        match key {
            "min_size" => {
                let refusal = "RolloverAction minSize value must be greater than 0";
                rollover.min_size = Some(size(key, value, refusal)?);
            }
            "min_primary_shard_size" => {
                let refusal =
                    "RolloverActionConfig minPrimaryShardSize value must be greater than 0";
                rollover.min_primary_shard_size = Some(size(key, value, refusal)?);
            }
            "min_doc_count" => {
                let refusal = "RolloverAction minDocs value must be greater than 0";
                rollover.min_doc_count = Some(count(value, 1, refusal)?);
            }
            "min_index_age" => rollover.min_index_age = Some(time(key, value)?),
            "copy_alias" => rollover.copy_alias = given::flag(value)?,
            _ => return Err(invalid_field(key, "RolloverAction")),
        }
    }
    Ok(rollover)
}

fn parse_transition(node: &Node) -> Result<Transition, IndexError> {
    let (mut state_name, mut conditions) = (None, None);
    for field in bodies::object(node)? {
        match field.name.as_str() {
            "state_name" => state_name = Some(text(&field.value)?),
            "conditions" => conditions = Some(condition::read(&field.value)?),
            key => return Err(invalid_field(key, "Transition")),
        }
    }
    Ok(Transition {
        state_name: state_name.ok_or_else(|| invalid("Transition state name is null"))?,
        conditions,
    })
}

/// Who is told when an action has failed for good.
pub(super) fn parse_error_notification(node: &Node) -> Result<Notification, IndexError> {
    bodies::message(node, "ErrorNotification", "ErrorNotification")
}

pub(super) fn parse_template(value: &Value, now_ms: i64) -> Result<IsmTemplate, IndexError> {
    let empty = Map::new();
    let template = object(Some(value), &empty);
    if let Some(key) = template
        .keys()
        .find(|key| !["index_patterns", "priority", "last_updated_time"].contains(&key.as_str()))
    {
        return Err(invalid_field(key, "ISMTemplate"));
    }
    let index_patterns = array(template.get("index_patterns"))
        .iter()
        .map(|pattern| pattern.as_str().unwrap_or_default().to_owned())
        .collect();
    let priority = template.get("priority").map_or(Ok(0), |value| {
        value
            .as_i64()
            .ok_or_else(|| invalid(format!("For input string: \"{value}\"")))
    })?;
    if priority < 0 {
        return Err(invalid("Requires priority to be >= 0"));
    }
    Ok(IsmTemplate {
        index_patterns,
        priority,
        last_updated_time: now_ms,
    })
}

#[cfg(test)]
pub(super) mod tests;
