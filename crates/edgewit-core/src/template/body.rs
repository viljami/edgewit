//! The `PUT /_index_template/{name}` body, and merging a template into a create body (T-149).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{IndexTemplate, data_stream, hidden};
use crate::{
    alias,
    create_body::CreateBody,
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind, Node},
};

/// Parses a template body for template `name`, and checks that its `template` is a create body Edgewit accepts.
///
/// # Errors
///
/// `invalid_index_template_exception` for a bad name or pattern, `illegal_argument_exception`
/// without `index_patterns`, `x_content_parse_exception` for an unknown key, `action_request_validation_exception`
/// for a negative priority, and the create body's errors.
pub fn parse(name: &str, body: &[u8]) -> Result<IndexTemplate, IndexError> {
    let text = String::from_utf8_lossy(body);
    let node = json_tree::parse(&text).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    let invalid = |cause: String| {
        IndexError::of(
            ErrorKind::InvalidIndexTemplateException,
            format!("index_template [{name}] invalid, cause [{cause}]"),
        )
    };
    if name.to_lowercase() != name {
        return Err(invalid(
            "Validation Failed: 1: name must be lower cased;".into(),
        ));
    }
    let mut template = IndexTemplate {
        index_patterns: Vec::new(),
        settings: None,
        mappings: None,
        aliases: None,
        priority: None,
        version: None,
        meta: None,
        composed_of: Vec::new(),
        data_stream: None,
    };
    for field in node.fields().unwrap_or_default() {
        let value = field.value.to_value();
        match field.name.as_str() {
            "index_patterns" => {
                template.index_patterns = match value {
                    Value::String(one) => vec![one],
                    Value::Array(many) => many
                        .into_iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect(),
                    _ => return Err(unknown(field)),
                };
            }
            "template" => set_template(&mut template, &field.value)?,
            "composed_of" => {
                template.composed_of = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect();
            }
            "priority" => {
                let priority = value.as_i64().ok_or_else(|| unknown(field))?;
                template.priority =
                    Some(u64::try_from(priority).map_err(|_| {
                        IndexError::validation("index template priority must be >= 0")
                    })?);
            }
            "version" => template.version = Some(value.as_u64().ok_or_else(|| unknown(field))?),
            "_meta" => template.meta = Some(value),
            "data_stream" => template.data_stream = Some(data_stream::parse(&field.value)?),
            _ => return Err(unknown(field)),
        }
    }
    if template.index_patterns.is_empty() {
        return Err(IndexError::illegal_argument("Required [index_patterns]"));
    }
    for pattern in &template.index_patterns {
        if pattern.starts_with('_') {
            return Err(invalid(format!(
                "Validation Failed: 1: index_pattern [{pattern}] must not start with '_';"
            )));
        }
    }
    if template.is_global() && template.hides() {
        return Err(IndexError::validation(hidden::GLOBAL));
    }
    Ok(template)
}

fn unknown(field: &Field) -> IndexError {
    IndexError::x_content(
        field.pos,
        "index_template",
        &format!("unknown field [{}]", field.name),
        None,
    )
}

/// Reads `template`'s settings, mappings and aliases, and checks them as a create body; [`check_limits`] checks how
/// large the mappings are, once the template is complete.
pub(super) fn set_template(template: &mut IndexTemplate, node: &Node) -> Result<(), IndexError> {
    let Kind::Object(fields) = &node.kind else {
        return Err(IndexError::parse("[template] must be an object"));
    };
    for field in fields {
        let value = field.value.to_value();
        match field.name.as_str() {
            "settings" => template.settings = Some(flatten(&value)),
            "mappings" => template.mappings = Some(value),
            "aliases" => {
                let aliases = alias::parse_map(&value)?.into_iter();
                let shown = aliases.map(|(name, alias)| (name, alias.render()));
                template.aliases = Some(shown.collect());
            }
            _ => {
                return Err(IndexError::x_content(
                    field.pos,
                    "template",
                    &format!("unknown field [{}]", field.name),
                    None,
                ));
            }
        }
    }
    CreateBody::read(&serde_json::to_vec(&create_body(template, &Map::new())).unwrap_or_default())?;
    Ok(())
}

/// Refuses a composed template whose mappings are larger than its settings allow a new index's to be.
///
/// # Errors
///
/// Those of [`Mappings::check_limits`](crate::mapping::Mappings::check_limits).
pub(super) fn check_limits(composed: &IndexTemplate) -> Result<(), IndexError> {
    let body = create_body(composed, &Map::new());
    CreateBody::parse(&serde_json::to_vec(&body).unwrap_or_default()).map(|_| ())
}

/// Settings as flat `index.`-prefixed keys with string values, as OpenSearch normalizes them.
pub(crate) fn flatten(settings: &Value) -> BTreeMap<String, Value> {
    fn walk(prefix: &str, value: &Value, out: &mut BTreeMap<String, Value>) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    walk(&path, value, out);
                }
            }
            Value::String(_) | Value::Null => {
                out.insert(indexed(prefix), value.clone());
            }
            other => {
                out.insert(indexed(prefix), Value::String(other.to_string()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk("", settings, &mut out);
    out
}

fn indexed(key: &str) -> String {
    if key.starts_with("index.") {
        key.to_owned()
    } else {
        format!("index.{key}")
    }
}

/// Flat settings nested by their dots, as `GET` shows them.
#[must_use]
pub fn nest(settings: &BTreeMap<String, Value>) -> Value {
    let mut root = Map::new();
    for (key, value) in settings {
        let mut node = &mut root;
        let parts: Vec<&str> = key.split('.').collect();
        let (last, path) = parts.split_last().unwrap_or((&"", &[]));
        for part in path {
            node = node
                .entry((*part).to_owned())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .unwrap_or_else(|| unreachable!("settings keys never prefix a value"));
        }
        node.insert((*last).to_owned(), value.clone());
    }
    Value::Object(root)
}

/// The create body for a new index: `template`'s settings, mappings and aliases under `body`'s own, which win.
fn create_body(template: &IndexTemplate, body: &Map<String, Value>) -> Value {
    let mut settings: BTreeMap<String, Value> = template.settings.clone().unwrap_or_default();
    if let Some(own) = body.get("settings") {
        settings.extend(flatten(own));
    }
    let mut merged = body.clone();
    if !settings.is_empty() {
        merged.insert(
            "settings".into(),
            Value::Object(settings.into_iter().collect()),
        );
    }
    if let Some(mappings) = &template.mappings {
        let mut mappings = mappings.clone();
        if let Some(own) = body.get("mappings") {
            deep_merge(&mut mappings, own);
        }
        merged.insert("mappings".into(), mappings);
    }
    if let Some(aliases) = &template.aliases {
        let mut aliases = aliases.clone();
        if let Some(Value::Object(own)) = body.get("aliases") {
            aliases.extend(own.clone());
        }
        merged.insert("aliases".into(), Value::Object(aliases));
    }
    Value::Object(merged)
}

/// `over` merged into `base`: objects key by key, `dynamic_templates` by name, anything else replaced.
pub(super) fn deep_merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                match base.get_mut(key) {
                    Some(Value::Array(existing))
                        if key == "dynamic_templates" && value.is_array() =>
                    {
                        merge_named(existing, value.as_array().map_or(&[], Vec::as_slice));
                    }
                    Some(existing) => deep_merge(existing, value),
                    None => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, over) => *base = over.clone(),
    }
}

/// Dynamic templates of a later layer merged into an earlier one's, as OpenSearch composes them: one with a name
/// already there takes its place, a new one goes last.
fn merge_named(base: &mut Vec<Value>, over: &[Value]) {
    let name = |template: &Value| {
        template
            .as_object()
            .and_then(|named| named.keys().next().cloned())
    };
    for template in over {
        match base
            .iter_mut()
            .find(|existing| name(existing).is_some() && name(existing) == name(template))
        {
            Some(existing) => *existing = template.clone(),
            None => base.push(template.clone()),
        }
    }
}

/// A create body with `template` applied, ready for [`CreateBody::parse`]. A body that is not a JSON object is
/// returned as it is, so the create body's own error reports it.
#[must_use]
pub fn merge(template: &IndexTemplate, body: &[u8]) -> Vec<u8> {
    let own = if body.iter().all(u8::is_ascii_whitespace) {
        Map::new()
    } else {
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(own)) => own,
            _ => return body.to_vec(),
        }
    };
    serde_json::to_vec(&create_body(template, &own)).unwrap_or_else(|_| body.to_vec())
}
