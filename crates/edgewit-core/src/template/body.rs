//! The `PUT /_index_template/{name}` body, and merging a template into a create body (T-149).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{IndexTemplate, data_stream, hidden};
use crate::{
    alias,
    analysis::{definitions, params},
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
    let mut template = IndexTemplate::default();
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

/// Reads `template`'s settings, mappings and aliases, and checks them as a create body; [`check_mappings`] and
/// [`check_analyzers`] check the rest once the template is complete.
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
    CreateBody::read_parts(&own_body(template))?;
    Ok(())
}

/// Refuses a composed template whose mappings are larger than its settings allow a new index's to be, or name an analyzer
/// that it does not define.
///
/// # Errors
///
/// Those of [`CreateBody::parse`].
pub(super) fn check_mappings(composed: &IndexTemplate) -> Result<(), IndexError> {
    CreateBody::parse(&own_body(composed)).map(|_| ())
}

/// The mappings of an index that the composed template makes, as `GET /{index}` shows them.
///
/// # Errors
///
/// Those of [`CreateBody::parse`].
pub(super) fn mappings(composed: &IndexTemplate) -> Result<Value, IndexError> {
    Ok(CreateBody::parse(&own_body(composed))?.mappings.render())
}

/// Refuses a composed template whose settings define analyzers that cannot be built.
///
/// # Errors
///
/// Those of [`IndexSettings::analyzers`](crate::settings::IndexSettings::analyzers).
pub(super) fn check_analyzers(composed: &IndexTemplate) -> Result<(), IndexError> {
    let body = CreateBody::read_parts(&own_body(composed))?;
    body.settings.analyzers().map(|_| ())
}

/// The create body that `template` alone makes.
pub(super) fn own_body(template: &IndexTemplate) -> Vec<u8> {
    serde_json::to_vec(&create_body(template, &Map::new(), over)).unwrap_or_default()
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
            Value::Array(items) if indexed(prefix).starts_with(definitions::PREFIX) => {
                let items = items.iter().map(|item| Value::from(params::text(item)));
                out.insert(indexed(prefix), items.collect());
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
    let mut root = Value::Object(Map::new());
    for (key, value) in settings {
        *place(&mut root, key) = value.clone();
    }
    root
}

/// Where the setting `key` goes in the nested settings `root`. Beside a setting that has a value of its own, such as
/// `index.knn`, those under it keep their dot: `{"knn": "true", "knn.advanced": {…}}`.
pub fn place<'a>(root: &'a mut Value, key: &str) -> &'a mut Value {
    let mut node = root;
    let mut name = String::new();
    for part in key.split('.') {
        if name.is_empty() {
            part.clone_into(&mut name);
        } else if node[&name].is_null() || node[&name].is_object() {
            node = &mut node[&name];
            part.clone_into(&mut name);
        } else {
            name = format!("{name}.{part}");
        }
    }
    &mut node[&name]
}

/// The create body for a new index: `template`'s settings, mappings and aliases under `body`'s own, which win.
fn create_body(template: &IndexTemplate, body: &Map<String, Value>, over: Over) -> Value {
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
        let own = body.get("mappings");
        let mappings = own.map_or_else(|| mappings.clone(), |own| over(mappings, own));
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

/// How the mappings of a create body go over those of a template.
type Over = fn(&Value, &Value) -> Value;

/// Those of a composable template.
fn over(under: &Value, own: &Value) -> Value {
    let mut out = under.clone();
    deep_merge(&mut out, own);
    out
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
    merge_with(template, body, over)
}

/// [`merge`], with mappings joined as `over` does.
pub(super) fn merge_with(template: &IndexTemplate, body: &[u8], over: Over) -> Vec<u8> {
    let own = if body.iter().all(u8::is_ascii_whitespace) {
        Map::new()
    } else {
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(own)) => own,
            _ => return body.to_vec(),
        }
    };
    serde_json::to_vec(&create_body(template, &own, over)).unwrap_or_else(|_| body.to_vec())
}
