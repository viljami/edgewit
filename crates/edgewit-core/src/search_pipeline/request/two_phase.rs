//! `neural_sparse_two_phase_processor` (ADR 0300): a sparse search first looks for the tokens that weigh much, and scores
//! only the best of what it finds by the others too.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/neural-sparse-query-two-phase-processor/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};

use super::{DEFAULT_SIZE, State, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, java},
    json_tree,
    search::{
        describe::java_float,
        query::{self, Query},
        sparse::{
            self, Tokens,
            prune::{Kind, Prune},
        },
    },
    vector,
};

pub(super) const TYPE: &str = "neural_sparse_two_phase_processor";
const PARAMETERS: &str = "two_phase_parameter";

/// The least `max_window_size`.
const LEAST_WINDOW: i32 = 50;

#[derive(Debug)]
struct TwoPhase {
    is_enabled: bool,
    prune: Prune,
    /// How many hits the second phase scores for each that the search shows.
    expansion: f32,
    max_window: i32,
}

pub(super) fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let is_enabled = config.boolean("enabled", true)?;
    let given = config.opt_map(PARAMETERS)?.unwrap_or_default();
    let number = |name: &str, default: f64| match given.get(name) {
        None => Ok(default),
        Some(value) => value.as_f64().ok_or_else(|| {
            let kind = java::type_name(value);
            let why =
                format!("[{PARAMETERS}.{name}] property isn't a number, but of type [{kind}]");
            config.error(None, why)
        }),
    };
    let ratio: f32 = number("prune_ratio", 0.4)?.as_();
    let expansion: f32 = number("expansion_rate", 5.0)?.as_();
    // As Java makes an `int` of a number: a whole one loses its upper bits.
    let max_window = match given.get("max_window_size").and_then(Value::as_i64) {
        Some(whole) => whole.as_(),
        None => number("max_window_size", 10_000.0)?.as_(),
    };
    let kind = match given.get("prune_type") {
        None => Kind::MaxRatio,
        Some(name) => Kind::named(&java::to_string(name))?,
    };
    let prune = Prune::new(kind, ratio)?;
    if expansion < 1.0 {
        return Err(IndexError::illegal_argument(format!(
            "The {PARAMETERS}.expansion_rate must >= 1.0. Received: {expansion:.6}"
        )));
    }
    if max_window < LEAST_WINDOW {
        return Err(IndexError::illegal_argument(format!(
            "The {PARAMETERS}.max_window_size must >= {LEAST_WINDOW}. Received: \n{max_window}"
        )));
    }
    Ok(Box::new(TwoPhase {
        is_enabled,
        prune,
        expansion,
        max_window,
    }))
}

impl Step for TwoPhase {
    fn run(&self, body: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        if !self.is_enabled || self.prune.is_idle() || !is_by_score(body.get("sort")) {
            return Ok(());
        }
        // The search itself refuses a query with a mistake, and tells where it is.
        let Some(query) = body.get_mut("query").filter(|query| is_read(query)) else {
            return Ok(());
        };
        let mut later = Vec::new();
        self.split(query, 1.0, &mut later)?;
        if later.is_empty() {
            return Ok(());
        }
        let window = self.window(body)?;
        let own = match body.remove("rescore") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(rescorers)) => rescorers,
            Some(rescorer) => vec![rescorer],
        };
        // The scores of the first phase have been multiplied by these.
        let weights = own
            .iter()
            .filter_map(|rescorer| float(rescorer.pointer("/query/query_weight")));
        let weight: f32 = weights.product();
        let query = json!({"bool": {"should": later, "boost": java_float(weight)}});
        let second = json!({"window_size": window, "query": {"rescore_query": query}});
        let rescorers = own.into_iter().chain([second]).collect();
        body.insert("rescore".to_owned(), Value::Array(rescorers));
        Ok(())
    }
}

impl TwoPhase {
    /// Leaves the tokens that weigh much in the `neural_sparse` of `query`, and in those that a `bool` should match, and adds
    /// queries for the others to `later`. `boost` is that of what is around `query`.
    fn split(
        &self,
        query: &mut Value,
        boost: f32,
        later: &mut Vec<Value>,
    ) -> Result<(), IndexError> {
        if let Some(bool) = query.get_mut("bool") {
            let boost = boost * float(bool.get("boost")).unwrap_or(1.0);
            return match bool.get_mut("should") {
                Some(Value::Array(clauses)) => clauses
                    .iter_mut()
                    .try_for_each(|clause| self.split(clause, boost, later)),
                Some(clause) => self.split(clause, boost, later),
                None => Ok(()),
            };
        }
        let Some(body) = query.get_mut("neural_sparse") else {
            return Ok(());
        };
        let read = json_tree::parse(&body.to_string()).map_err(IndexError::parse)?;
        let Query::Sparse(read) = sparse::parse(&read)? else {
            return Ok(());
        };
        let Tokens::Given(tokens) = read.tokens else {
            return Err(IndexError::illegal_argument(format!(
                "[{TYPE}] needs the [query_tokens] of a [neural_sparse] query, not a [query_text]"
            )));
        };
        let (heavy, light) = self.prune.split(tokens)?;
        if let Some(params) = body.get_mut(&read.field) {
            params["query_tokens"] = shown(heavy);
        }
        let boost = java_float(boost * read.boost);
        let params = json!({"query_tokens": shown(light), "boost": boost});
        later.push(json!({"neural_sparse": {read.field: params}}));
        Ok(())
    }

    /// How many hits the second phase scores in the search `body`.
    fn window(&self, body: &Map<String, Value>) -> Result<i32, IndexError> {
        let size = body.get("size").and_then(Value::as_u64);
        let size: f32 = size.unwrap_or(DEFAULT_SIZE).as_();
        let window: i32 = (size * self.expansion).as_();
        let most = self.max_window;
        if window > most {
            return Err(IndexError::illegal_argument(format!(
                "The two-phase window size of {TYPE} should be [0,{most}], but get the value of {window}"
            )));
        }
        Ok(window)
    }
}

/// Whether `query` is one that a search takes.
fn is_read(query: &Value) -> bool {
    json_tree::parse(&query.to_string()).is_ok_and(|query| query::parse(&query).is_ok())
}

/// Whether hits sorted by `sort` have the best scores first, without which no search is scored again.
fn is_by_score(sort: Option<&Value>) -> bool {
    let only = match sort {
        None | Some(Value::Null) => return true,
        Some(Value::Array(sorts)) => match sorts.as_slice() {
            [] => return true,
            [only] => only,
            _ => return false,
        },
        Some(only) => only,
    };
    match only {
        Value::String(name) => name == "_score",
        _ => only.get("_score").is_some_and(|order| {
            let order = order.get("order").unwrap_or(order);
            order
                .as_str()
                .is_none_or(|order| order.eq_ignore_ascii_case("desc"))
        }),
    }
}

/// `value` as a query reads a number.
fn float(value: Option<&Value>) -> Option<f32> {
    vector::read::number(value?).ok()
}

/// `tokens` as `query_tokens` has them. The weights are texts, as JSON has no `NaN`.
fn shown(tokens: Vec<(String, f32)>) -> Value {
    let shown = |(token, weight)| (token, Value::from(java_float(weight)));
    Value::Object(tokens.into_iter().map(shown).collect())
}

#[cfg(test)]
mod tests;
