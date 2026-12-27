//! What a template says, checked as the body of a new index, and merged into one (T-149).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::IndexTemplate;
use crate::{
    alias,
    analysis::{definitions, params},
    create_body::{self, CreateBody},
    error::IndexError,
    mapping::Mappings,
    settings::{IndexSettings, given::joined},
};

/// Refuses a template with settings that cannot be read.
///
/// # Errors
///
/// The first setting's own, with the others as `suppressed`.
pub(super) fn check_values(template: &IndexTemplate) -> Result<(), IndexError> {
    let settings = template.settings.clone().unwrap_or_default();
    let read = IndexSettings::read(&Value::Object(settings.into_iter().collect()))?;
    joined(read.wrong).map_or(Ok(()), Err)
}

/// Refuses a template with settings, analyzers or mappings that no index can have.
///
/// # Errors
///
/// Those of [`check_settings`] and [`CreateBody::parse`].
pub(super) fn check_parts(template: &IndexTemplate) -> Result<(), IndexError> {
    check_settings(template)?;
    mappings(template).map(drop)
}

/// Refuses a composed template whose settings cannot be read or define analyzers that cannot be built.
///
/// # Errors
///
/// Those of [`IndexSettings`].
pub(super) fn check_settings(composed: &IndexTemplate) -> Result<(), IndexError> {
    let Some(settings) = composed.settings.clone() else {
        return Ok(());
    };
    let given = Value::Object(settings.into_iter().collect());
    let settings = IndexSettings::parse(&given)?;
    settings.check_active_in_template(&given)?;
    settings.analyzers()?;
    settings.order()?;
    settings.similarities().map(drop)
}

/// Refuses a composed template with an alias whose filter is not a query.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`, caused by the query's own.
pub(super) fn check_filters(composed: &IndexTemplate) -> Result<(), IndexError> {
    let aliases = composed.aliases.iter().flatten();
    aliases
        .filter_map(|(name, alias)| Some((name, alias.get("filter")?)))
        .try_for_each(|(name, filter)| alias::check_filter(name, filter).map(drop))
}

/// The mappings of an index that the composed template makes, as `GET /{index}` shows them.
///
/// # Errors
///
/// Those of [`CreateBody::parse`]: also for mappings that are larger than the settings allow, or name an analyzer that
/// they do not define.
pub(super) fn mappings(composed: &IndexTemplate) -> Result<Value, IndexError> {
    if let Some(mappings) = &composed.mappings {
        // A create body has its own error for `_doc`.
        Mappings::parse(mappings).map_err(|error| error.wrapped(create_body::MAPPING))?;
    }
    let own = IndexTemplate {
        aliases: None,
        ..composed.clone()
    };
    Ok(CreateBody::parse(&own_body(&own))?.mappings.render())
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
                    // Its lists say together what a document shows, so one layer gives them all.
                    Some(existing) if key == "_source" => existing.clone_from(value),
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
