//! `ip2geo`: what a datasource knows of an IP address (ADR 0441). The database is in an index, so the processor asks for it
//! as others ask models, and the document waits.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ip2geo/>

use serde_json::{Map, Value, json};

use super::{Env, Flow, Step, geoip::address};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, models::Wish},
};

/// The most bytes of the name of a datasource.
const LONGEST: usize = 127;

/// Characters that no name of a file has everywhere, as OpenSearch lists them.
const NO_FILE: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];

/// How many documents may share a request for places.
const TOGETHER: usize = 256;

/// What is wrong with `name` as the name of a datasource, in OpenSearch's words; nothing when it can be one.
#[must_use]
pub fn wrong_name(name: &str) -> Vec<String> {
    if name.trim().is_empty() {
        return vec!["datasource name must not be empty".to_owned()];
    }
    let mut wrong = Vec::new();
    if name.contains(NO_FILE) {
        let listed = NO_FILE.map(String::from).join(", ");
        wrong.push(format!(
            "datasource name must not contain the following characters [{listed}]"
        ));
    }
    for character in ['#', ':'] {
        if name.contains(character) {
            wrong.push(format!("datasource name must not contain '{character}'"));
        }
    }
    if name.starts_with(['_', '-', '+']) {
        wrong.push("datasource name must not start with '_', '-', or '+'".to_owned());
    }
    let length = name.len();
    if length > LONGEST {
        wrong.push(format!(
            "datasource name is too long, ({length} > {LONGEST})"
        ));
    }
    if name == "." || name == ".." {
        wrong.push("datasource name must not be '.' or '..'".to_owned());
    }
    wrong
}

#[derive(Debug)]
struct Ip2Geo {
    field: String,
    target: String,
    datasource: String,
    /// All that is known without it.
    properties: Option<Vec<String>>,
    ignore_missing: bool,
}

/// Parses `ip2geo`: `field`, `target_field`, `datasource`, `properties`, `ignore_missing`. The datasource need not be
/// there yet.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing or wrong options.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config.opt_string("target_field")?;
    let datasource = config.string("datasource")?;
    let properties = config.opt_list("properties")?;
    let ignore_missing = config.boolean("ignore_missing", false)?;
    if let Some(wrong) = wrong_name(&datasource).first() {
        return Err(config.error(Some("datasource"), format!("[datasource] {wrong}")));
    }
    Ok(Box::new(Ip2Geo {
        field,
        target: target.unwrap_or_else(|| "ip2geo".to_owned()),
        datasource,
        properties,
        ignore_missing,
    }))
}

impl Ip2Geo {
    /// The chosen properties of `known`.
    fn chosen(&self, mut known: Map<String, Value>) -> Value {
        if let Some(properties) = &self.properties {
            known.retain(|name, _| properties.contains(name));
        }
        known.into()
    }
}

impl Step for Ip2Geo {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = match doc.get(&self.field) {
            Ok(Value::Null) => return Ok(Flow::Continue),
            Err(_) if self.ignore_missing => return Ok(Flow::Continue),
            value => value?,
        };
        let addresses: Option<Vec<&str>> = match value {
            Value::String(address) => Some(vec![address]),
            Value::Array(addresses) => addresses.iter().map(Value::as_str).collect(),
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "field [{}] should contain only string or array of strings",
                    self.field
                )));
            }
        };
        let is_list = value.is_array();
        let addresses = addresses.ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "array in field [{}] should only contain strings",
                self.field
            ))
        })?;
        // One address has many ways to be written.
        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|text| address(text).map(|address| address.to_string()))
            .collect::<Result<_, _>>()?;
        let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
        let models = env.models()?;
        let Some(places) = models.answers(&self.datasource, Wish::Place, &addresses, TOGETHER)?
        else {
            // This run is thrown away.
            return Ok(Flow::Continue);
        };
        if places.contains(&Value::Bool(false)) {
            doc.set(&self.target, json!({"error": "ip2geo_data_expired"}))?;
            return Ok(Flow::Continue);
        }
        let known = places.into_iter().filter_map(|place| match place {
            Value::Object(known) if !known.is_empty() => Some(self.chosen(known)),
            _ => None,
        });
        let mut known: Vec<Value> = known.collect();
        if !known.is_empty() {
            let value = if is_list {
                known.into()
            } else {
                known.remove(0)
            };
            doc.set(&self.target, value)?;
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
