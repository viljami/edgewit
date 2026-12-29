//! What OpenSearch checks of a template by itself, before it goes with others: its name, patterns, settings and aliases.

use serde_json::{Map, Value};

use super::IndexTemplate;
use crate::{
    alias::{self, Alias},
    error::{ErrorKind, IndexError, numbered},
    name::INVALID_CHARS_LIST,
    settings::{IndexSettings, cluster_wide, given::joined, private},
};

/// The characters that a pattern may not have, but for `*`.
const INVALID: [char; 9] = [' ', '"', '\\', '<', '|', ',', '>', '/', '?'];

/// Settings that OpenSearch reads once more to compare them with those of the cluster, in this order: their own error
/// comes before all others.
const READ_AGAIN: [&str; 4] = [
    "index.number_of_replicas",
    "index.number_of_search_replicas",
    "index.auto_expand_replicas",
    "index.refresh_interval",
];

/// Checks the template `name`, and brings its aliases into the form in which they are shown.
///
/// # Errors
///
/// `invalid_index_template_exception` with everything wrong with the name, the patterns and the settings; the error of
/// a setting or an alias itself where OpenSearch gives that.
pub(super) fn check(name: &str, template: &mut IndexTemplate) -> Result<(), IndexError> {
    let mut faults = of_name(name);
    for pattern in &template.index_patterns {
        faults.extend(of_pattern(pattern));
    }
    if let Some(settings) = &template.settings {
        let settings = settings.clone().into_iter().collect();
        faults.extend(of_settings(&Value::Object(settings))?);
    }
    if template.is_global() && template.hides() {
        faults.push("global templates may not specify the setting index.hidden".to_owned());
    }
    if !faults.is_empty() {
        let list = numbered(&faults);
        return Err(IndexError::of(
            ErrorKind::InvalidIndexTemplateException,
            format!("index_template [{name}] invalid, cause [{list}]"),
        ));
    }
    let Some(given) = template.aliases.take() else {
        return Ok(());
    };
    let mut aliases = Map::new();
    for (name, given) in given {
        aliases.insert(name.clone(), alias(&name, &given)?.render());
        if template.index_patterns.contains(&name) {
            return Err(IndexError::illegal_argument(format!(
                "alias [{name}] cannot be the same as any pattern in [{}]",
                template.index_patterns.join(", ")
            )));
        }
    }
    template.aliases = Some(aliases);
    Ok(())
}

fn of_name(name: &str) -> Vec<String> {
    let mut faults = Vec::new();
    for (sign, shown) in [
        (' ', "a space"),
        (',', "a ','"),
        ('#', "a '#'"),
        ('*', "a '*'"),
    ] {
        if name.contains(sign) {
            faults.push(format!("name must not contain {shown}"));
        }
    }
    if name.starts_with('_') {
        faults.push("name must not start with '_'".to_owned());
    }
    if name.to_lowercase() != name {
        faults.push("name must be lower cased".to_owned());
    }
    faults
}

fn of_pattern(pattern: &str) -> Vec<String> {
    let mut faults = Vec::new();
    if pattern.contains(' ') {
        faults.push(format!(
            "index_patterns [{pattern}] must not contain a space"
        ));
    }
    for sign in [',', '#', ':'] {
        if pattern.contains(sign) {
            faults.push(format!(
                "index_pattern [{pattern}] must not contain a '{sign}'"
            ));
        }
    }
    if pattern.starts_with('_') {
        faults.push(format!("index_pattern [{pattern}] must not start with '_'"));
    }
    if pattern.contains(INVALID) {
        faults.push(format!(
            "index_pattern [{pattern}] must not contain the following characters {INVALID_CHARS_LIST}"
        ));
    }
    faults
}

/// What is wrong with `settings`: first each one that cannot be read, then each one that a client may not set.
fn of_settings(settings: &Value) -> Result<Vec<String>, IndexError> {
    let read = IndexSettings::read(settings)?;
    // OpenSearch lists the errors only when the first is about a value.
    let by_name = |error: &IndexError| error.kind == ErrorKind::SettingsException;
    if read.wrong.first().is_some_and(|(_, error)| by_name(error)) {
        return joined(read.wrong).map_or(Ok(Vec::new()), Err);
    }
    for key in READ_AGAIN {
        let error = read.wrong.iter().find(|(wrong, _)| wrong == key);
        if let Some(error) = error.and_then(|(_, error)| read_again(key, settings, error)) {
            return Err(error);
        }
    }
    cluster_wide::check_refresh_in(settings)?;
    read.settings.check_active_in_template(settings)?;
    let mut faults: Vec<String> = read
        .wrong
        .iter()
        .map(|(_, error)| error.reason.clone())
        .collect();
    let unknown = read.wrong.iter().filter(|(_, error)| by_name(error));
    faults.extend(unknown.map(|(key, _)| format!("expected [{key}] to be private but it was not")));
    faults.extend(read.private.iter().map(|key| private::refusal(key)));
    faults.extend(cluster_wide::copies::faults_of(&read.settings));
    Ok(faults)
}

/// OpenSearch's error for the setting `key`, one of [`READ_AGAIN`], when it reads it again. A number of copies that is
/// only too small is no error then.
fn read_again(key: &str, settings: &Value, error: &IndexError) -> Option<IndexError> {
    if !key.starts_with("index.number_of") {
        return Some(error.clone());
    }
    let value = settings[key].as_str()?;
    if value.parse::<i32>().is_ok() {
        return None;
    }
    let why = format!("Failed to parse int setting [{key}] with value [{value}]");
    Some(IndexError::settings(why).with_caused_by(IndexError::number_format(value)))
}

/// The alias `name` of a template. As in OpenSearch, a part of an unexpected kind counts for nothing, and the filter is
/// a query only once an index gets the alias.
fn alias(name: &str, given: &Value) -> Result<Alias, IndexError> {
    if name.is_empty() {
        return Err(IndexError::illegal_argument("alias name is required"));
    }
    alias::validate_name(name)?;
    let Some(given) = given.as_object() else {
        let why = format!("failed to parse alias [{name}]");
        return Err(IndexError::illegal_argument(why));
    };
    let mut alias = Alias::default();
    for (key, value) in given {
        match (key.as_str(), value) {
            ("filter", Value::Object(_)) => alias.filter = Some(value.clone()),
            ("filter" | "routing" | "index_routing" | "search_routing", Value::String(_))
            | ("is_write_index" | "is_hidden", Value::Bool(_)) => alias.set(name, key, value)?,
            _ => {}
        }
    }
    Ok(alias)
}
