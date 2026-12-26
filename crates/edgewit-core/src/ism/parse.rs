//! Parsing an ISM policy's parts, with the index-management plugin's messages (ADR 0016).

mod bodies;
mod condition;
mod fields;
mod shrink;

use serde_json::{Map, Value};

pub(super) use self::bodies::misplaced;
use self::fields::nothing;
use super::{
    Action, ActionKind, IsmTemplate, Retry, Rollover, Snapshot, State, Transition, budget,
    notification::Notification,
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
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

pub(super) fn time(key: &str, value: &Value) -> Result<String, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    units::given_ms(&text).map(|_| text.clone()).ok_or_else(|| {
        invalid(format!(
            "failed to parse setting [{key}] with value [{text}] as a time value: unit is missing or unrecognized"
        ))
    })
}

pub(super) fn size(key: &str, value: &Value) -> Result<String, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    units::bytes(&text).map(|_| text.clone()).ok_or_else(|| {
        invalid(format!(
            "failed to parse setting [{key}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        ))
    })
}

pub(super) fn count(value: &Value) -> Result<u64, IndexError> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        .ok_or_else(|| {
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            invalid(format!("For input string: \"{text}\""))
        })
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

/// The items of a list; one value stands for a list of it, and `null` for an empty one.
pub(super) fn items(node: &Node) -> &[Node] {
    match &node.kind {
        Kind::Array(items) => items,
        Kind::Null => &[],
        _ => std::slice::from_ref(node),
    }
}

pub(super) fn parse_state(node: &Node) -> Result<State, IndexError> {
    let empty = Map::new();
    let value = node.to_value();
    let state = object(Some(&value), &empty);
    if let Some(key) = state
        .keys()
        .find(|key| !["name", "actions", "transitions"].contains(&key.as_str()))
    {
        return Err(invalid_field(key, "State"));
    }
    let name = state
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("name is null"))?
        .to_owned();
    let actions = field(node, "actions")
        .map_or(&[][..], items)
        .iter()
        .map(parse_action)
        .collect::<Result<Vec<_>, _>>()?;
    let transitions = field(node, "transitions")
        .map_or(&[][..], items)
        .iter()
        .map(parse_transition)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(State {
        name,
        actions,
        transitions,
    })
}

pub(super) fn parse_action(action: &Node) -> Result<Action, IndexError> {
    let mut parsed = Action {
        timeout: None,
        retry: Retry::default(),
        kind: ActionKind::Delete,
    };
    let mut kind = None;
    for field in action.fields().unwrap_or_default() {
        let (key, node, value) = (&field.name, &field.value, &field.value.to_value());
        match key.as_str() {
            "timeout" => parsed.timeout = Some(time("timeout", value)?),
            "retry" => parsed.retry = parse_retry(value)?,
            "custom_action" | "custom" => return Err(invalid_field(key, "Actions")),
            "delete" => kind = Some(nothing(value, ActionKind::Delete)?),
            "close" => kind = Some(nothing(value, ActionKind::Close)?),
            "open" => kind = Some(nothing(value, ActionKind::Open)?),
            "read_only" => kind = Some(nothing(value, ActionKind::ReadOnly)?),
            "read_write" => kind = Some(nothing(value, ActionKind::ReadWrite)?),
            "replica_count" => {
                kind = Some(ActionKind::ReplicaCount(fields::REPLICAS.parse(value)?));
            }
            "index_priority" => {
                kind = Some(ActionKind::IndexPriority(fields::PRIORITY.parse(value)?));
            }
            "force_merge" => kind = Some(ActionKind::ForceMerge(fields::SEGMENTS.parse(value)?)),
            "rollover" => kind = Some(ActionKind::Rollover(parse_rollover(value)?)),
            "snapshot" => kind = Some(ActionKind::Snapshot(parse_snapshot(value)?)),
            "alias" => kind = Some(bodies::alias(node)?),
            "allocation" => kind = Some(bodies::allocation(node)?),
            "notification" => kind = Some(bodies::notification(node)?),
            "rollup" => kind = Some(bodies::rollup(node)?),
            "transform" => kind = Some(bodies::transform(node)?),
            "shrink" => kind = Some(shrink::read(node)?),
            name if UNSUPPORTED_ACTIONS.contains(&name) => {
                return Err(invalid(format!(
                    "Edgewit does not run the ISM action [{name}]"
                )));
            }
            _ => return Err(invalid_field(key, "Actions")),
        }
    }
    parsed.kind = kind.ok_or_else(|| invalid("Invalid field: [null] found in Actions."))?;
    Ok(parsed)
}

pub(super) fn parse_snapshot(value: &Value) -> Result<Snapshot, IndexError> {
    let (mut repository, mut snapshot) = (None, None);
    let empty = Map::new();
    for (key, value) in object(Some(value), &empty) {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        match key.as_str() {
            "repository" => repository = Some(text),
            "snapshot" => snapshot = Some(text),
            _ => return Err(invalid_field(key, "SnapshotAction")),
        }
    }
    Ok(Snapshot {
        repository: repository
            .ok_or_else(|| invalid("SnapshotAction repository must be specified"))?,
        snapshot: snapshot.ok_or_else(|| invalid("SnapshotAction snapshot must be specified"))?,
    })
}

pub(super) fn parse_retry(value: &Value) -> Result<Retry, IndexError> {
    let mut retry = Retry::default();
    let empty = Map::new();
    for (key, value) in object(Some(value), &empty) {
        match key.as_str() {
            "count" => retry.count = count(value)?,
            "backoff" => {
                retry.backoff = value.as_str().unwrap_or_default().to_ascii_lowercase();
            }
            "delay" => retry.delay = time("delay", value)?,
            _ => return Err(invalid_field(key, "ActionRetry")),
        }
    }
    Ok(retry)
}

pub(super) fn parse_rollover(value: &Value) -> Result<Rollover, IndexError> {
    let mut rollover = Rollover::default();
    let empty = Map::new();
    for (key, value) in object(Some(value), &empty) {
        match key.as_str() {
            "min_size" => rollover.min_size = Some(size(key, value)?),
            "min_primary_shard_size" => rollover.min_primary_shard_size = Some(size(key, value)?),
            "min_doc_count" => rollover.min_doc_count = Some(count(value)?),
            "min_index_age" => rollover.min_index_age = Some(time(key, value)?),
            "copy_alias" => rollover.copy_alias = value.as_bool().unwrap_or(false),
            _ => return Err(invalid_field(key, "RolloverAction")),
        }
    }
    Ok(rollover)
}

pub(super) fn parse_transition(node: &Node) -> Result<Transition, IndexError> {
    let (mut state_name, mut conditions) = (None, None);
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "state_name" => state_name = field.value.as_str().map(str::to_owned),
            "conditions" if matches!(field.value.kind, Kind::Null) => conditions = None,
            "conditions" => conditions = Some(condition::read(&field.value)?),
            key => return Err(invalid_field(key, "Transition")),
        }
    }
    Ok(Transition {
        state_name: state_name.ok_or_else(|| invalid("state_name is null"))?,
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
