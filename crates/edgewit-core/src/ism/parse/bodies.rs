//! The bodies of the actions that ADR 0305 brought, with the index-management plugin's messages.

use serde_json::{Map, Value, json};

use super::{ActionKind, invalid, invalid_field};
use crate::{
    alias::entry,
    error::{ErrorKind, IndexError},
    ism::{
        action::Allocation,
        aliases::AliasChange,
        notification::{Notification, Target},
        script::Script,
    },
    json_tree::{Field, Kind, Node, Pos},
    rollup,
    search::{given, params::text},
};

type Fields<'a> = Result<&'a [Field], IndexError>;

pub(in crate::ism) fn misplaced(expected: &str, node: &Node) -> IndexError {
    mistaken(expected, node.token(), node.pos)
}

pub(super) fn mistaken(expected: &str, found: &str, at: Pos) -> IndexError {
    let what =
        format!("Failed to parse object: expecting token of type [{expected}] but found [{found}]");
    IndexError::parsing(what, at)
}

pub(super) fn object(node: &Node) -> Fields<'_> {
    node.fields().ok_or_else(|| misplaced("START_OBJECT", node))
}

pub(in crate::ism) fn list(node: &Node) -> Result<&[Node], IndexError> {
    match &node.kind {
        Kind::Array(items) => Ok(items),
        _ => Err(misplaced("START_ARRAY", node)),
    }
}

/// The body of the action `config` with the one field `name`, or the error `missing`.
fn only<'a>(
    body: &'a Node,
    name: &str,
    config: &str,
    missing: &str,
) -> Result<&'a Node, IndexError> {
    let fields = object(body)?;
    if let Some(other) = fields.iter().find(|field| field.name != name) {
        return Err(invalid_field(&other.name, config));
    }
    let field = fields.first().ok_or_else(|| invalid(missing))?;
    Ok(&field.value)
}

pub(super) fn alias(body: &Node) -> Result<ActionKind, IndexError> {
    const NONE: &str = "At least one alias action needs to be specified.";
    let mut changes = Vec::new();
    for change in list(only(body, "actions", "AliasAction", NONE)?)? {
        let entry = entry::read(change).map_err(|wrong| *wrong.why)?;
        changes.push(AliasChange::of(entry)?);
    }
    if changes.is_empty() {
        return Err(invalid(NONE));
    }
    Ok(ActionKind::Alias(changes))
}

pub(super) fn allocation(body: &Node) -> Result<ActionKind, IndexError> {
    let mut allocation = Allocation::default();
    for field in object(body)? {
        let attributes = match field.name.as_str() {
            "require" => &mut allocation.require,
            "include" => &mut allocation.include,
            "exclude" => &mut allocation.exclude,
            "wait_for" => {
                allocation.wait_for = given::flag(&field.value)?;
                continue;
            }
            key => return Err(invalid_field(key, "AllocationAction")),
        };
        for attribute in object(&field.value)? {
            attributes.insert(attribute.name.clone(), text(&attribute.value)?);
        }
    }
    let Allocation {
        require,
        include,
        exclude,
        ..
    } = &allocation;
    if [require, include, exclude]
        .iter()
        .all(|given| given.is_empty())
    {
        return Err(invalid(
            "At least one allocation parameter need to be specified.",
        ));
    }
    Ok(ActionKind::Allocation(allocation))
}

pub(super) fn notification(body: &Node) -> Result<ActionKind, IndexError> {
    message(body, "NotificationAction", "Notification").map(ActionKind::Notification)
}

/// A message, whose errors name `class` and call it `name`.
pub(super) fn message(body: &Node, class: &str, name: &str) -> Result<Notification, IndexError> {
    let no_mustache = format!("{name} message template must be a mustache script");
    let (mut channel, mut destination, mut template) = (None, None, None);
    for field in object(body)? {
        let value = &field.value;
        let is_null = matches!(value.kind, Kind::Null) && class == "ErrorNotification";
        match field.name.as_str() {
            "channel" | "destination" if is_null => {}
            "channel" => channel = Some(read_channel(value)?),
            "destination" => destination = Some(read_destination(value)?),
            "message_template" => template = Some(read_template(value, &no_mustache)?),
            key => return Err(invalid_field(key, class)),
        }
    }
    let no_template = || invalid(format!("{class} message template is null"));
    let template = template.ok_or_else(no_template)?;
    let to = match (channel, destination) {
        (Some(_), Some(_)) => {
            return Err(invalid(format!(
                "{name} can only contain a single destination or channel"
            )));
        }
        (None, None) => {
            return Err(invalid(format!(
                "{name} must contain a destination or channel"
            )));
        }
        (Some(to), None) | (None, Some(to)) => to,
    };
    Ok(Notification { to, template })
}

fn unexpected(key: &str, of: &str) -> IndexError {
    let what = format!("Unexpected field: {key}, while parsing {of} destination");
    IndexError::of(ErrorKind::IllegalStateException, what)
}

fn read_channel(node: &Node) -> Result<Target, IndexError> {
    let mut id = None;
    for field in object(node)? {
        if field.name != "id" {
            return Err(unexpected(&field.name, "Channel"));
        }
        id = Some(text(&field.value)?);
    }
    let id = id.ok_or_else(|| invalid("Channel ID is null"))?;
    if id.is_empty() {
        return Err(invalid("Channel ID cannot be empty"));
    }
    Ok(Target::Channel(id))
}

fn read_destination(node: &Node) -> Result<Target, IndexError> {
    let mut found = None;
    for field in object(node)? {
        let address = match field.name.as_str() {
            "slack" => read_url(&field.value, "Slack")?,
            "chime" => read_url(&field.value, "Chime")?,
            "custom_webhook" => read_webhook(&field.value)?,
            key => return Err(invalid_field(key, "Destination")),
        };
        found = Some(Target::Destination(field.name.clone(), address));
    }
    found.ok_or_else(|| invalid("Must specify a destination type"))
}

fn read_url(node: &Node, of: &str) -> Result<Map<String, Value>, IndexError> {
    let mut address = Map::new();
    for field in object(node)? {
        if field.name != "url" {
            return Err(unexpected(&field.name, of));
        }
        address.insert(field.name.clone(), json!(text(&field.value)?));
    }
    if address.get("url").is_none_or(|url| url == "") {
        return Err(invalid("URL is null or empty"));
    }
    Ok(address)
}

fn read_webhook(node: &Node) -> Result<Map<String, Value>, IndexError> {
    let mut address = Map::from_iter(
        ["url", "scheme", "host", "path", "username", "password"]
            .map(|key| (key.to_owned(), Value::Null)),
    );
    address.insert("port".to_owned(), json!(-1));
    for key in ["query_params", "header_params"] {
        address.insert(key.to_owned(), json!({}));
    }
    for field in object(node)? {
        let (key, value) = (field.name.as_str(), &field.value);
        let read = match key {
            "username" | "password" if !matches!(value.kind, Kind::Null) => {
                return Err(invalid(format!(
                    "Edgewit does not sign in at a webhook: it cannot use [{key}]"
                )));
            }
            "url" | "scheme" | "host" | "path" | "username" | "password" => match value.kind {
                Kind::Null => Value::Null,
                _ => json!(text(value)?),
            },
            "port" => json!(given::int(value)?),
            "query_params" | "header_params" => {
                let mut params = Map::new();
                for param in object(value)? {
                    params.insert(param.name.clone(), json!(text(&param.value)?));
                }
                Value::Object(params)
            }
            _ => return Err(unexpected(key, "custom webhook")),
        };
        address.insert(key.to_owned(), read);
    }
    let lacks = |key: &str| address[key].as_str().is_none_or(str::is_empty);
    if lacks("url") && lacks("host") {
        return Err(invalid("Url or Host name must be provided."));
    }
    Ok(address)
}

/// The template at `node`, or the error `other` for one that is no mustache of its own.
pub(super) fn read_template(node: &Node, other: &str) -> Result<Script, IndexError> {
    if let Some(source) = node.as_str() {
        return Ok(Script {
            source: source.to_owned(),
            params: None,
        });
    }
    let (mut source, mut params, mut is_mustache) = (None, None, true);
    for field in object(node)? {
        let value = &field.value;
        match field.name.as_str() {
            "source" => source = Some(text(value)?),
            "lang" => is_mustache = value.as_str() == Some("mustache"),
            "id" => is_mustache = false,
            "params" => params = object(value).map(|_| value.to_value().as_object().cloned())?,
            key => return Err(invalid_field(key, "script")),
        }
    }
    if !is_mustache {
        return Err(invalid(other));
    }
    let source = source.ok_or_else(|| {
        invalid("must specify either [source] for an inline script or [id] for a stored script")
    })?;
    Ok(Script { source, params })
}

/// The fields of a job that `allowed` names, once the plugin's checks of its page size and texts have passed.
fn job(
    body: &Node,
    allowed: &[&str],
    unknown: impl Fn(&str) -> IndexError,
    target: &str,
) -> Result<Map<String, Value>, IndexError> {
    let mut job = Map::new();
    for field in object(body)? {
        let (key, value) = (field.name.as_str(), &field.value);
        if !allowed.contains(&key) {
            return Err(unknown(key));
        }
        let read = match key {
            "description" | "target_index" | "source_index" => json!(text(value)?),
            "page_size" => json!(given::int(value)?),
            "dimensions" | "metrics" | "groups" => {
                list(value)?;
                value.to_value()
            }
            _ => value.to_value(),
        };
        job.insert(key.to_owned(), read);
    }
    let size = job.get("page_size").and_then(Value::as_i64);
    if !size.is_some_and(|size| (1..=10_000).contains(&size)) {
        return Err(invalid("Page size must be between 1 and 10000"));
    }
    for (key, name) in [("description", "Description"), ("target_index", target)] {
        if job.get(key).is_none_or(|text| text == "") {
            return Err(invalid(format!("{name} cannot be empty")));
        }
    }
    Ok(job)
}

pub(super) fn rollup(body: &Node) -> Result<ActionKind, IndexError> {
    let body = only(
        body,
        "ism_rollup",
        "RollupAction",
        "RollupAction rollup is null",
    )?;
    let unknown = |key: &str| match key {
        "routing_field" | "target_index_settings" => {
            invalid(format!("Edgewit does not support [{key}] in a rollup job"))
        }
        _ => invalid(format!(
            "Invalid field, [{key}] not supported in ISM Rollup."
        )),
    };
    let allowed = [
        "description",
        "source_index",
        "target_index",
        "page_size",
        "dimensions",
        "metrics",
    ];
    let mut job = job(body, &allowed, unknown, "Target Index")?;
    let dimensions = job.get("dimensions").and_then(Value::as_array);
    let is_date = |dimension: &&Value| dimension.get("date_histogram").is_some();
    let dates = dimensions.into_iter().flatten().filter(is_date).count();
    if dates != 1 {
        return Err(invalid(
            "Must specify precisely one date histogram dimension",
        ));
    }
    if dimensions
        .and_then(|given| given.first())
        .is_none_or(|first| !is_date(&first))
    {
        return Err(invalid("The first dimension must be a date histogram"));
    }
    // The rest is as in a rollup job, whose indices are known only when the action runs.
    let mut whole = job.clone();
    whole.insert("source_index".to_owned(), json!("source"));
    whole.insert("target_index".to_owned(), json!("target"));
    whole.insert(
        "schedule".to_owned(),
        json!({"interval": {"period": 1, "unit": "Minutes"}}),
    );
    let whole = json!({"rollup": whole}).to_string();
    let mut shown = rollup::Job::parse("", whole.as_bytes(), 0)?.render(None);
    // The rollup API itself still takes such a field.
    let metrics = shown["metrics"].as_array().into_iter().flatten();
    if let Some(field) = metrics
        .filter(|field| field["metrics"] == json!([]))
        .find_map(|field| field["source_field"].as_str())
    {
        return Err(invalid(format!(
            "Must specify at least one metric to aggregate on for {field}"
        )));
    }
    for key in ["dimensions", "metrics"] {
        job.insert(key.to_owned(), shown[key].take());
    }
    Ok(ActionKind::Rollup(Value::Object(job)))
}

/// A transform job, whose groups, query and aggregations are read by who knows transforms.
pub(super) fn transform(body: &Node) -> Result<ActionKind, IndexError> {
    let body = only(
        body,
        "ism_transform",
        "TransformAction",
        "TransformAction transform is null.",
    )?;
    let unknown = |key: &str| invalid(format!("Invalid field [{key}] found in ISM Transform."));
    let allowed = [
        "description",
        "target_index",
        "page_size",
        "data_selection_query",
        "groups",
        "aggregations",
    ];
    let job = job(body, &allowed, unknown, "TargetIndex")?;
    let groups = job.get("groups").and_then(Value::as_array);
    if groups.is_none_or(Vec::is_empty) {
        return Err(invalid("Groups cannot be empty"));
    }
    Ok(ActionKind::Transform(Value::Object(job)))
}
