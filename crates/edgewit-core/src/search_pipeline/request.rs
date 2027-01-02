//! The processors that change a search before it runs: `filter_query`, `oversample`, `neural_query_enricher`, and those
//! that choose its shards.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/filter-query-processor/>
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/oversample-processor/>

pub mod agentic;
mod ml_inference;
mod routing;
mod script;
mod two_phase;
mod visit;

use std::{fmt::Debug, sync::Arc};

use serde_json::{Map, Value, json};

use super::{State, original_size, unknown};
use crate::{
    error::IndexError,
    ingest::{config::Config, java},
    json_tree,
    painless::Carried,
    scripts::Scripts,
    search::query,
};

/// How many hits a search shows that does not say.
const DEFAULT_SIZE: u64 = 10;

/// One change of a search.
pub trait Step: Debug + Send + Sync {
    /// Changes `body`, that of a `_search`. A step that has to ask a model leaves it as it is, and runs again.
    ///
    /// # Errors
    ///
    /// The change is not possible.
    fn run(&self, body: &mut Map<String, Value>, state: &mut State) -> Result<(), IndexError>;

    /// The models that it gives `neural` queries which name none (ADR 0341).
    fn models(&self) -> Option<&DefaultModels> {
        None
    }

    /// Whether it asks a model what to make of the search.
    fn asks_model(&self) -> bool {
        false
    }

    /// Whether the search makes no sense when it fails, whatever `ignore_failure` says.
    fn is_needed(&self) -> bool {
        false
    }
}

/// The step of the processor type `config.kind()`, from its own options. That of a script finds the stored `scripts`.
pub(super) fn parse(
    config: &mut Config,
    scripts: Option<&Arc<Scripts>>,
) -> Result<Box<dyn Step>, IndexError> {
    match config.kind() {
        "filter_query" => {
            let Some(filter) = config.opt_map("query")? else {
                return Err(IndexError::illegal_argument(
                    "Did not specify the query property in processor of type filter_query",
                ));
            };
            let filter = Value::Object(filter);
            let node = json_tree::parse(&filter.to_string()).map_err(IndexError::parse)?;
            query::parse(&node)?;
            Ok(Box::new(FilterQuery(filter)))
        }
        "question_rewrite" => {
            config.string("model_id")?;
            Ok(Box::new(Unchanged))
        }
        "oversample" => {
            let factor = java::to_string(&config.value("sample_factor")?);
            let Ok(factor) = factor.parse::<f64>() else {
                return Err(config.error(
                    Some("sample_factor"),
                    format!("[sample_factor] property cannot be converted to a double [{factor}]"),
                ));
            };
            if factor.is_nan() || factor < 1.0 {
                return Err(config.error(
                    Some("sample_factor"),
                    "[sample_factor] Value must be >= 1.0",
                ));
            }
            let prefix = config.opt_string("context_prefix")?;
            Ok(Box::new(Oversample {
                factor,
                keeps: original_size(prefix.as_deref()),
            }))
        }
        "neural_query_enricher" => {
            let every = config.opt_string("default_model_id")?;
            let by_field = config.opt_map("neural_field_default_id")?;
            if every.is_none() && by_field.is_none() {
                return Err(IndexError::illegal_argument(
                    "model Id or neural info map either of them should be provided",
                ));
            }
            let by_field = by_field.unwrap_or_default();
            Ok(Box::new(DefaultModels { every, by_field }))
        }
        "agentic_query_translator" => agentic::parse(config),
        "ml_inference" => ml_inference::parse(config),
        "script" => script::parse(config, scripts),
        "neural_sparse_two_phase_processor" => two_phase::parse(config),
        _ => routing::parse(config)?.ok_or_else(|| unknown(config.kind())),
    }
}

/// The models of `neural` and `neural_sparse` queries that name none. The server asks a model before the search runs, so these are read then
/// ([`super::Pipeline::model_for`]), and nothing is left to do when the step's turn comes.
#[derive(Debug)]
pub struct DefaultModels {
    every: Option<String>,
    by_field: Map<String, Value>,
}

impl DefaultModels {
    /// The model for queries of `field`.
    pub(super) fn of(&self, field: &str) -> Option<String> {
        let own = self.by_field.get(field).map(java::to_string);
        own.or_else(|| self.every.clone())
    }
}

impl Step for DefaultModels {
    fn run(&self, _: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        Ok(())
    }

    fn models(&self) -> Option<&DefaultModels> {
        Some(self)
    }
}

/// Only finds what its query finds too, with the scores of the search's own.
/// `question_rewrite`, which takes a model and, in OpenSearch too, changes nothing.
#[derive(Debug)]
struct Unchanged;

impl Step for Unchanged {
    fn run(&self, _: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        Ok(())
    }
}

#[derive(Debug)]
struct FilterQuery(Value);

impl Step for FilterQuery {
    fn run(&self, body: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        // A `hybrid` has a filter of its own, and cannot be a clause.
        let hybrid = body
            .get_mut("query")
            .and_then(|query| query.get_mut("hybrid"));
        if let Some(Value::Object(hybrid)) = hybrid {
            let filters: Vec<Value> = [Some(self.0.clone()), hybrid.remove("filter")]
                .into_iter()
                .flatten()
                .collect();
            hybrid.insert("filter".to_owned(), json!({"bool": {"filter": filters}}));
            return Ok(());
        }
        let mut both = json!({"filter": [self.0]});
        if let Some(own) = body.remove("query").filter(|query| !query.is_null()) {
            both["must"] = json!([own]);
        }
        body.insert("query".to_owned(), json!({"bool": both}));
        Ok(())
    }
}

/// Asks for `factor` times as many hits, and keeps how many the search asked for.
#[derive(Debug)]
struct Oversample {
    factor: f64,
    keeps: String,
}

impl Step for Oversample {
    fn run(&self, body: &mut Map<String, Value>, state: &mut State) -> Result<(), IndexError> {
        let asked = body.get("size").and_then(Value::as_u64);
        let size = asked.unwrap_or(DEFAULT_SIZE);
        let kept = i32::try_from(size).unwrap_or(i32::MAX);
        state.kept.insert(self.keeps.clone(), Carried::Int(kept));
        let few = u32::try_from(size).unwrap_or(u32::MAX);
        let more = (f64::from(few) * self.factor)
            .ceil()
            .min(f64::from(i32::MAX));
        let more: u64 = format!("{more:.0}").parse().unwrap_or(size);
        body.insert("size".to_owned(), more.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests;
