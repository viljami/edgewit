//! `user_agent`: the browser, operating system and device that a user agent string names, in the fields of the Elastic
//! Common Schema, or with `"ecs": false` in the older ones.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/user-agent/>

mod patterns;

use serde_json::{Map, Value, json};

use self::patterns::{Agent, Named};
use super::{Env, Flow, Step, case::not_a_string};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document},
};

/// The properties that may be asked for, in OpenSearch's order.
const PROPERTIES: [&str; 12] = [
    "NAME", "MAJOR", "MINOR", "PATCH", "OS", "OS_NAME", "OS_MAJOR", "OS_MINOR", "DEVICE", "BUILD",
    "ORIGINAL", "VERSION",
];

/// The file of expressions that is built in.
const BUILT_IN: &str = "_default_";

/// What stands for a browser, system or device that no expression knows.
const OTHER: &str = "Other";

#[derive(Debug)]
struct UserAgent {
    field: String,
    target: String,
    /// In lower case.
    properties: Vec<String>,
    common_schema: bool,
    ignore_missing: bool,
}

/// Parses `user_agent`: `field`, `target_field`, `regex_file`, `properties`, `ignore_missing`, `ecs`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing or wrong options, and for any `regex_file` but the built-in one.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| "user_agent".to_owned());
    let file = config.opt_string("regex_file")?;
    let properties = config.opt_list("properties")?;
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let common_schema = config.boolean("ecs", true)?;
    if let Some(file) = file.filter(|file| file != BUILT_IN) {
        return Err(config.error(
            Some("regex_file"),
            format!(
                "[regex_file] regex file [{file}] doesn't exist (has to exist at node startup)"
            ),
        ));
    }
    for property in properties.iter().flatten() {
        if !PROPERTIES.contains(&property.to_uppercase().as_str()) {
            return Err(config.error(
                Some("properties"),
                format!(
                    "[properties] illegal property value [{property}]. valid values are [{}]",
                    PROPERTIES.join(", ")
                ),
            ));
        }
    }
    let properties = properties.map_or_else(
        || PROPERTIES.map(str::to_lowercase).to_vec(),
        |given| given.iter().map(|name| name.to_lowercase()).collect(),
    );
    Ok(Box::new(UserAgent {
        field,
        target,
        properties,
        common_schema,
        ignore_missing,
    }))
}

impl Step for UserAgent {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        if !self.ignore_missing && doc.get(&self.field) == Ok(&Value::Null) {
            return Err(IndexError::illegal_argument(format!(
                "field [{}] is null, cannot parse user-agent.",
                self.field
            )));
        }
        let text = match doc.get_present(&self.field, self.ignore_missing)? {
            None => return Ok(Flow::Continue),
            Some(Value::String(text)) => text.clone(),
            Some(other) => return Err(not_a_string(&self.field, other)),
        };
        let agent = Agent::of(&text);
        let mut fields = if self.common_schema {
            common(&agent, &text)
        } else {
            older(&agent)
        };
        fields.retain(|name, _| self.properties.iter().any(|property| property == name));
        doc.set(&self.target, Value::Object(fields))?;
        Ok(Flow::Continue)
    }
}

/// The fields of the Elastic Common Schema.
fn common(agent: &Agent, text: &str) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("name".to_owned(), json!(name(agent.browser.as_ref())));
    out.insert("original".to_owned(), json!(text));
    out.insert(
        "device".to_owned(),
        json!({"name": name(agent.device.as_ref())}),
    );
    if let Some(version) = agent.browser.as_ref().and_then(Named::version) {
        out.insert("version".to_owned(), json!(version));
    }
    if let Some(system) = &agent.system {
        let mut os = json!({"name": system.name});
        if let Some(version) = system.version() {
            os["full"] = json!(format!("{} {version}", system.name));
            os["version"] = json!(version);
        }
        out.insert("os".to_owned(), os);
    }
    out
}

/// The fields of `"ecs": false`.
fn older(agent: &Agent) -> Map<String, Value> {
    let system = agent.system.as_ref();
    let mut out = Map::new();
    let mut put = |key: &str, value: Option<&str>| {
        if let Some(value) = value {
            out.insert(key.to_owned(), json!(value));
        }
    };
    put("name", Some(name(agent.browser.as_ref())));
    put("device", Some(name(agent.device.as_ref())));
    put("os_name", Some(name(system)));
    for (at, key) in ["major", "minor", "patch", "build"].into_iter().enumerate() {
        put(key, part(agent.browser.as_ref(), at));
    }
    put("os_major", part(system, 0));
    put("os_minor", part(system, 1));
    let full = system.map_or_else(
        || OTHER.to_owned(),
        |system| match system.version() {
            Some(version) => format!("{} {version}", system.name),
            None => system.name.clone(),
        },
    );
    put("os", Some(&full));
    out
}

fn name(named: Option<&Named>) -> &str {
    named.map_or(OTHER, |named| &named.name)
}

fn part(named: Option<&Named>, at: usize) -> Option<&str> {
    named?.version[at].as_deref()
}

#[cfg(test)]
mod tests;
