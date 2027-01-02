//! Ingest pipelines (ADR 0042): stored lists of processors that change a document before it is indexed, run by the
//! `pipeline` parameter of the write APIs and the `index.default_pipeline` and `index.final_pipeline` settings, and
//! tried out with `_simulate`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/index/>

pub mod config;
pub mod counts;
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
pub mod semantic;
pub mod store;
mod unflatten;

use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};

use serde_json::{Map, Value, json};

use self::{
    counts::Operation,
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
    /// Its runs.
    counted: Arc<Operation>,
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
            counted: Arc::default(),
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
            counted: Arc::default(),
        }
    }

    /// Goes on counting where `old`, the pipeline that this one replaces, stands. As in OpenSearch, the processors do
    /// so when there are as many as before, and each when its type is the same.
    fn count_on(&mut self, old: &Self) {
        self.counted = Arc::clone(&old.counted);
        if self.processors.len() == old.processors.len() {
            for (new, old) in self.processors.iter_mut().zip(&old.processors) {
                new.count_on(old);
            }
        }
    }

    /// What it did, for `_nodes/stats`.
    fn stats(&self) -> Value {
        let mut shown = self.counted.shown();
        let processors: Vec<Value> = self.processors.iter().map(Processor::stats).collect();
        shown["processors"] = json!(processors);
        shown
    }

    /// Runs the pipeline, stored as `id`, on `doc`.
    ///
    /// # Errors
    ///
    /// The failure no `ignore_failure` or `on_failure` handled.
    pub fn run(&self, id: &str, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let since = Instant::now();
        // As in OpenSearch, a verbose `_simulate` counts only the pipelines that its own one runs.
        let counts = env.trace.is_none() || !env.running.is_empty();
        let result = match &self.unloaded {
            Some(error) => Err(error.clone()),
            None => self.run_loaded(id, doc, env),
        };
        if counts {
            env.ended(&self.counted, since, result.is_err());
        }
        result
    }

    fn run_loaded(
        &self,
        id: &str,
        doc: &mut Document,
        env: &mut Env<'_>,
    ) -> Result<Flow, IndexError> {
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
