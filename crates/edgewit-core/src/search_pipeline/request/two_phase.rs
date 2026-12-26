//! `neural_sparse_two_phase_processor` (ADR 0344): finds documents by the strongest words of the search's `neural_sparse`
//! queries, and adds what the other words say only to the best of them, as a `rescore`.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/neural-sparse-query-two-phase-processor/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};

use super::{DEFAULT_SIZE, State, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, java},
    java_number,
    prune::{Kind, Prune, Words},
    search::neural_sparse::{NAME, Part},
};

const PARAMETER: &str = "two_phase_parameter";

/// The least that `max_window_size` can be.
const LEAST_WINDOW: i32 = 50;

/// How many times as many documents as the search asks for are scored by all words.
#[derive(Debug)]
struct TwoPhase {
    prune: Prune,
    expansion: f32,
    max_window: i32,
}

/// Does nothing.
#[derive(Debug)]
struct Off;

/// Parses `neural_sparse_two_phase_processor`: `enabled`, and in `two_phase_parameter` `prune_type`, `prune_ratio`,
/// `expansion_rate` and `max_window_size`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a number that is out of its range.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let is_on = config.boolean("enabled", true)?;
    let parameters = config.opt_map(PARAMETER)?.unwrap_or_default();
    let number = |name: &str, default: f64| match parameters.get(name) {
        None => Ok(default),
        Some(Value::Number(number)) => Ok(number.as_f64().unwrap_or(default)),
        Some(_) => Err(config.error(Some(PARAMETER), format!("[{name}] is not a number"))),
    };
    let ratio: f32 = number("prune_ratio", 0.4)?.as_();
    let expansion: f32 = number("expansion_rate", 5.0)?.as_();
    // As Java makes an `int` of a number: a whole one loses its upper bits.
    let max_window: i32 = match parameters.get("max_window_size").and_then(Value::as_i64) {
        Some(whole) => whole.as_(),
        None => number("max_window_size", 10_000.0)?.as_(),
    };
    let kind = match parameters.get("prune_type") {
        None => Kind::MaxRatio,
        Some(name) => Kind::named(&java::to_string(name))?,
    };
    let prune = Prune::new(kind, ratio)?;
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    if expansion < 1.0 {
        return refused(format!(
            "The two_phase_parameter.expansion_rate must >= 1.0. Received: {expansion:.6}"
        ));
    }
    if max_window < LEAST_WINDOW {
        return refused(format!(
            "The two_phase_parameter.max_window_size must >= 50. Received: \n{max_window}"
        ));
    }
    if !is_on || ratio == 0.0 {
        return Ok(Box::new(Off));
    }
    Ok(Box::new(TwoPhase {
        prune,
        expansion,
        max_window,
    }))
}

impl Step for Off {
    fn run(&self, _: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        Ok(())
    }
}

impl Step for TwoPhase {
    fn run(&self, body: &mut Map<String, Value>, _: &mut State) -> Result<(), IndexError> {
        // A `rescore` goes with no other order.
        if body.get("sort").is_some_and(|sort| !is_by_score(sort)) {
            return Ok(());
        }
        let mut others = Vec::new();
        if let Some(query) = body.get_mut("query") {
            self.split(query, 1.0, &mut others)?;
        }
        if others.is_empty() {
            return Ok(());
        }
        let size = body.get("size").and_then(Value::as_i64);
        let size: f32 = size.unwrap_or(DEFAULT_SIZE.as_()).as_();
        let window: i32 = (size * self.expansion).as_();
        if window > self.max_window || window < 0 {
            return Err(IndexError::illegal_argument(format!(
                "The two-phase window size of neural_sparse_two_phase_processor should be [0,{}], but get the value of \
                 {window}",
                self.max_window
            )));
        }
        let mut rescores = match body.remove("rescore") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(rescores)) => rescores,
            Some(rescore) => vec![rescore],
        };
        // So much is left of the query's own score.
        let weight = rescores.iter().filter_map(|rescore| {
            let weight = rescore.pointer("/query/query_weight")?;
            java_number::parse_float(&java::to_string(weight))
        });
        let weight: f32 = weight.product();
        rescores.push(json!({
            "window_size": window,
            "query": {"rescore_query": {"bool": {"should": others, "boost": weight}}}
        }));
        body.insert("rescore".to_owned(), rescores.into());
        Ok(())
    }
}

impl TwoPhase {
    /// Leaves each `neural_sparse` query of `query`, itself or in the `should` of a `bool`, its strongest words, and adds
    /// one with the others to `others`. `boost` is that of what is around it.
    ///
    /// # Errors
    ///
    /// A word has a weight that is not above 0.
    fn split(
        &self,
        query: &mut Value,
        boost: f32,
        others: &mut Vec<Value>,
    ) -> Result<(), IndexError> {
        if let Some(bool) = query.get_mut("bool").and_then(Value::as_object_mut) {
            let boost = boost * boost_of(bool);
            match bool.get_mut("should") {
                Some(Value::Array(queries)) => {
                    for query in queries {
                        self.split(query, boost, others)?;
                    }
                }
                Some(query) => self.split(query, boost, others)?,
                None => {}
            }
            return Ok(());
        }
        let fields = query.get_mut(NAME).and_then(Value::as_object_mut);
        for (field, params) in fields.into_iter().flatten() {
            let Some(params) = params.as_object_mut() else {
                continue;
            };
            self.prune.split(words(params))?;
            let mut other = params.clone();
            other.remove("_name");
            other.insert("boost".to_owned(), (boost * boost_of(params)).into());
            Part::Weak.put(self.prune, &mut other);
            others.push(json!({NAME: {field: other}}));
            Part::Strong.put(self.prune, params);
        }
        Ok(())
    }
}

/// The words that the query with `params` gives itself, as far as they are right: the search refuses the others.
fn words(params: &Map<String, Value>) -> Words {
    let given = params.get("query_tokens").and_then(Value::as_object);
    let read = given.into_iter().flatten().filter_map(|(word, weight)| {
        let weight = java_number::parse_float(&java::to_string(weight))?;
        Some((word.clone(), weight))
    });
    read.collect()
}

fn boost_of(params: &Map<String, Value>) -> f32 {
    let boost = params.get("boost").map(java::to_string);
    boost
        .and_then(|boost| java_number::parse_float(&boost))
        .unwrap_or(1.0)
}

/// Whether `sort` puts the best score first, as a search does that has none.
fn is_by_score(sort: &Value) -> bool {
    match sort {
        Value::Array(sorts) => match sorts.as_slice() {
            [] => true,
            [only] => is_by_score(only),
            _ => false,
        },
        Value::String(field) => field == "_score",
        Value::Object(fields) => fields.iter().all(|(field, how)| {
            let order = how.get("order").unwrap_or(how).as_str();
            field == "_score" && order.is_none_or(|order| order.eq_ignore_ascii_case("desc"))
        }),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
