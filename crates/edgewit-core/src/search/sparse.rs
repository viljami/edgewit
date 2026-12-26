//! `neural_sparse` (ADR 0300): the documents of a `rank_features` field that have any of some tokens, scored by the
//! weights that both sides give them. The tokens are in the query, or an analyzer makes them of its text.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/neural-sparse/>

use std::collections::HashMap;

use super::{
    describe::java_float,
    query::{Bool, Query},
    rank_feature::{Function, RankFeature},
    refused::Refused,
};
use crate::{
    fields, java_hash,
    mapping::{FieldType, Mappings},
};

mod parse;
pub mod prune;

pub use parse::parse;

/// The analyzer of a query that names none. It comes with a model, so an index has it only when it defines it.
const DEFAULT_ANALYZER: &str = "bert-uncased";

/// The most that a token can weigh, as Lucene sets it.
const MOST: f32 = 64.0;

/// A parsed `neural_sparse` query.
#[derive(Debug, Clone, PartialEq)]
pub struct Sparse {
    pub field: String,
    pub tokens: Tokens,
    /// Whether it has a `filter`, which only a `sparse_vector` field takes.
    pub is_filtered: bool,
    pub boost: f32,
}

/// What a query looks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Tokens {
    /// Tokens and their weights, in the order in which OpenSearch reads them.
    Given(Vec<(String, f32)>),
    /// The tokens that `analyzer` makes of `text`. A payload is the weight of its token, which is 1 without one.
    Of { text: String, analyzer: String },
}

impl Sparse {
    /// The query on an index with `mappings`: any of the tokens, each a linear `rank_feature`.
    #[must_use]
    pub fn on(&self, mappings: &Mappings) -> Query {
        self.any(mappings)
            .unwrap_or_else(|why| Refused::query(None, why))
    }

    fn any(&self, mappings: &Mappings) -> Result<Query, String> {
        let field = fields::lookup(mappings, &self.field);
        if !matches!(field, Some(FieldType::RankFeatures)) {
            return Err("[neural_sparse] query only works on [rank_features] fields".to_owned());
        }
        if self.is_filtered {
            return Err(
                "[neural_sparse] [method_parameters.filter] only works on [sparse_vector] fields"
                    .to_owned(),
            );
        }
        let tokens = match &self.tokens {
            Tokens::Given(tokens) => tokens.clone(),
            Tokens::Of { text, analyzer } => analyzed(mappings, text, analyzer)?,
        };
        if tokens.is_empty() {
            return Ok(Query::MatchNone);
        }
        let field = mappings.target(&self.field);
        let clause = |(token, weight): (String, f32)| {
            if weight > 0.0 && weight <= MOST {
                return Ok(Query::RankFeature(RankFeature {
                    field: format!("{field}.{token}"),
                    function: Function::Linear,
                    boost: weight,
                }));
            }
            if weight.is_nan() {
                return Err("boost must be a positive float, got NaN".to_owned());
            }
            let (most, weight) = (java_float(MOST), java_float(weight));
            Err(format!("weight must be in (0, {most}], got: {weight}"))
        };
        Ok(Query::Bool(Bool {
            should: tokens.into_iter().map(clause).collect::<Result<_, _>>()?,
            boost: self.boost,
            ..Bool::default()
        }))
    }
}

/// The tokens that the analyzer called `name` makes of `text`, without those that weigh nothing.
fn analyzed(mappings: &Mappings, text: &str, name: &str) -> Result<Vec<(String, f32)>, String> {
    let Some(analyzer) = mappings.analyzers.analyzer(name) else {
        return Err(format!("Analyzer [{name}] not found in shard context. "));
    };
    let mut weights = HashMap::new();
    for token in analyzer.analyze(text) {
        let weight = match token.payload.as_deref() {
            None => 1.0,
            Some(&[a, b, c, d, ..]) => f32::from_be_bytes([a, b, c, d]),
            Some(_) => return Err("failed to parse query token weight from analyzer. ".to_owned()),
        };
        if weight > 0.0 {
            weights.insert(token.text, weight);
        }
    }
    let mut tokens: Vec<_> = weights.into_iter().collect();
    tokens.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    java_hash::in_map_order(&mut tokens, |(token, _)| token);
    Ok(tokens)
}

#[cfg(test)]
mod tests;
