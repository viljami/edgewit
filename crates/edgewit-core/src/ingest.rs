//! Ingest pipelines (ADR 0042): stored lists of processors that change a document before it is indexed, run by the
//! `pipeline` parameter of the write APIs and the `index.default_pipeline` and `index.final_pipeline` settings, and
//! tried out with `_simulate`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/index/>

pub mod config;
pub mod dissect;
pub mod document;
pub mod geo;
pub mod grok;
pub mod index_name;
pub mod java;
pub mod limit;
pub mod models;
pub mod mustache;
pub mod processor;
pub mod routing;
pub mod store;
mod unflatten;

use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value};

use self::{
    document::Document,
    geo::Databases,
    processor::{Env, Flow, Processor, parse_list, run_all, set_back},
};
use crate::{
    error::{ErrorKind, IndexError},
    scripts::Scripts,
};

/// The first release whose pipelines run scripts (ADR 0487).
pub const SCRIPTS_SINCE: (u64, u64) = (35, 1);

/// Whether a pipeline, or a part of one, has a `script` processor or an `if`.
#[must_use]
pub fn has_scripts(body: &Value) -> bool {
    match body {
        Value::Object(fields) => {
            let is_script = |name: &str| matches!(name, "script" | "if");
            { fields.iter() }.any(|(name, value)| is_script(name) || has_scripts(value))
        }
        Value::Array(items) => items.iter().any(has_scripts),
        _ => false,
    }
}

/// What processors use besides the document.
#[derive(Debug, Default)]
pub struct Stores {
    /// Those of `geoip`.
    pub databases: Databases,
    /// The stored scripts, once the node has them.
    pub scripts: OnceLock<Arc<Scripts>>,
}

/// Now, as `_ingest.timestamp` holds it: `2026-01-02T03:04:05.123456789Z`.
#[must_use]
pub fn timestamp() -> String {
    jiff::Timestamp::now().to_string()
}

/// A parsed pipeline.
#[derive(Debug)]
pub struct Pipeline {
    processors: Vec<Processor>,
    on_failure: Vec<Processor>,
    /// Why it cannot run: a stored one whose body is refused now.
    unloaded: Option<IndexError>,
}

impl Pipeline {
    /// Parses the body of `PUT /_ingest/pipeline/{id}`: `processors`, and `description`, `version`, `on_failure`. Its
    /// processors use `stores`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for a body it refuses, and a 400 for what Edgewit does not support.
    pub fn parse(id: &str, body: &Value, stores: &Stores) -> Result<Self, IndexError> {
        let Value::Object(map) = body else {
            return Err(IndexError::parse("request body is required"));
        };
        let mut map: Map<String, Value> = map.clone();
        let processors = match map.remove("processors") {
            Some(value) => parse_list(&value, "processors", stores)?,
            None => {
                return Err(
                    IndexError::parse("[processors] required property is missing")
                        .with_metadata("property_name", "processors"),
                );
            }
        };
        let on_failure = match map.remove("on_failure") {
            Some(value) => parse_list(&value, "on_failure", stores)?,
            None => Vec::new(),
        };
        map.remove("description");
        map.remove("version");
        if !map.is_empty() {
            let names: Vec<&str> = map.keys().map(String::as_str).collect();
            return Err(IndexError::parse(format!(
                "pipeline [{id}] doesn't support one or more provided configuration parameters [{}]",
                names.join(", ")
            )));
        }
        Ok(Self {
            processors,
            on_failure,
            unloaded: None,
        })
    }

    /// How many processors it has, those of the `on_failure` lists included. As in OpenSearch, a `foreach` is one.
    #[must_use]
    pub fn processors(&self) -> usize {
        let all = self.processors.iter().chain(&self.on_failure);
        all.map(Processor::count).sum()
    }

    /// The stored pipeline `id`, which `refused` keeps from running: every document fails with it, as in OpenSearch.
    #[must_use]
    pub fn unloaded(id: &str, refused: &IndexError) -> Self {
        Self {
            processors: Vec::new(),
            on_failure: Vec::new(),
            unloaded: Some(IndexError::of(
                ErrorKind::IllegalStateException,
                format!(
                    "pipeline with id [{id}] could not be loaded, caused by [OpenSearchParseException[{}]]",
                    refused.reason
                ),
            )),
        }
    }

    /// Runs the pipeline, stored as `id`, on `doc`.
    ///
    /// # Errors
    ///
    /// The failure no `ignore_failure` or `on_failure` handled.
    pub fn run(&self, id: &str, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        if let Some(error) = &self.unloaded {
            return Err(error.clone());
        }
        env.running.push(id.to_owned());
        let previous = doc
            .ingest_mut()
            .insert("pipeline".into(), Value::String(id.to_owned()));
        let result = run_all(&self.processors, &self.on_failure, doc, env);
        let mut result = result.map_err(|failure| failure.error);
        let parts = result.as_mut().map_or(&mut [][..], Flow::parts);
        set_back("pipeline", previous.as_ref(), doc, parts);
        env.running.pop();
        result
    }
}

#[cfg(test)]
mod tests;
