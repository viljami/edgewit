//! `neural_sparse` (ADR 0344): the documents whose `rank_features` field has some of the query's words, scored by the sum
//! of what each word weighs in the query times what it weighs in the document. The words come with the query, from an
//! analyzer, or from a model, which the server asks before it parses the search.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/neural-sparse/>

use serde_json::{Map, Value};

use super::{
    compile::{Compiled, Context},
    describe::{boosted, java_float},
    limits, uncreated,
};
use crate::{
    analysis::{registry::Analyzers, tokenizer::BERT},
    error::{ErrorKind, IndexError},
    features, fields, java_hash,
    mapping::{FieldType, Mappings},
    prune::{Prune, Words},
};
use scorer::{SparseQuery, Word};

pub(super) mod parse;
mod part;
mod scorer;

pub use parse::{check, given, parse};
pub use part::Part;

pub const NAME: &str = "neural_sparse";

const WORDS: &str = "query_tokens";

/// The most that a word can weigh in a query, as in Lucene.
const MOST: f32 = 64.0;

/// A parsed `neural_sparse` query.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NeuralSparse {
    pub field: String,
    pub words: Option<Words>,
    pub text: Option<String>,
    pub model: Option<String>,
    pub analyzer: Option<String>,
    has_filter: bool,
    /// Which of the words count, when not all do.
    part: Option<(Part, Prune)>,
    pub boost: f32,
}

impl NeuralSparse {
    /// The model that has to be asked for the words.
    #[must_use]
    pub fn asks(&self) -> Option<&str> {
        self.model.as_deref().filter(|_| self.words.is_none())
    }

    /// Gives `query`, an object with this query, the `words` that the model found.
    pub fn answered(&self, query: &mut Map<String, Value>, words: Value) {
        let params = query
            .get_mut(NAME)
            .and_then(|body| body.get_mut(&self.field));
        if let Some(params) = params.and_then(Value::as_object_mut) {
            params.insert(WORDS.to_owned(), words);
        }
    }

    /// The words and their weights.
    ///
    /// # Errors
    ///
    /// The analyzer is not there, or gives words something else than a weight.
    fn words(&self, analyzers: &Analyzers) -> Result<Words, IndexError> {
        if let Some(words) = &self.words {
            return Ok(words.clone());
        }
        let name = self.analyzer.as_deref().unwrap_or(BERT);
        let analyzer = analyzers.analyzer(name).ok_or_else(|| {
            let why = format!("Analyzer [{name}] not found in shard context. ");
            IndexError::illegal_argument(why)
        })?;
        let mut words = Words::new();
        for token in analyzer.analyze(self.text.as_deref().unwrap_or_default()) {
            let weight = match token.payload.as_deref() {
                None => 1.0,
                Some(bytes) => bytes
                    .first_chunk::<4>()
                    .map(|bytes| f32::from_be_bytes(*bytes))
                    .ok_or_else(|| {
                        let why = "failed to parse query token weight from analyzer. ";
                        IndexError::of(ErrorKind::Exception, why)
                    })?,
            };
            if weight <= 0.0 {
                continue;
            }
            match words.iter_mut().find(|(word, _)| *word == token.text) {
                Some((_, before)) => *before = weight,
                None => words.push((token.text, weight)),
            }
        }
        java_hash::in_map_order(&mut words, |(word, _)| word);
        Ok(words)
    }

    /// The words, when the query can be asked of its field.
    fn read(&self, mappings: &Mappings) -> Result<Words, IndexError> {
        let refused = |why: String| Err(IndexError::illegal_argument(why));
        let mapped = fields::lookup(mappings, &self.field);
        if !matches!(mapped, Some(FieldType::RankFeatures)) {
            return refused(format!(
                "[{NAME}] query only works on [rank_features] fields"
            ));
        }
        if self.has_filter {
            return refused(format!(
                "[{NAME}] [method_parameters.filter] only works on [sparse_vector] fields"
            ));
        }
        let mut words = self.words(&mappings.analyzers)?;
        if let Some((part, prune)) = self.part {
            words = part.of(prune, words)?;
        }
        for (_, weight) in &words {
            if weight.is_nan() {
                return refused("boost must be a positive float, got NaN".to_owned());
            }
            if !(*weight > 0.0 && *weight <= MOST) {
                return refused(format!(
                    "weight must be in (0, {}], got: {}",
                    java_float(MOST),
                    java_float(*weight)
                ));
            }
        }
        Ok(words)
    }
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field of another type, a weight that is not above 0, or an analyzer that
/// is not there; its error for too many clauses.
pub fn compile(ctx: &Context<'_>, query: &NeuralSparse) -> Result<Compiled, IndexError> {
    let words = query.read(ctx.mappings);
    let words = words.map_err(|why| uncreated::by(ctx, why))?;
    limits::check_clauses(ctx, words.len())?;
    let field = ctx.mappings.target(&query.field).into_owned();
    let words = words.into_iter().map(|(text, weight)| Word {
        path: features::path(&field, &text),
        text,
        weight: weight * query.boost,
    });
    Ok(Box::new(SparseQuery {
        words: words.collect(),
        field,
    }))
}

/// `query` as Lucene shows it.
#[must_use]
pub fn describe(mappings: &Mappings, query: &NeuralSparse) -> String {
    let field = mappings.target(&query.field);
    let words = query.read(mappings).unwrap_or_default();
    let clauses = words.iter().map(|(word, weight)| {
        let clause =
            format!("FeatureQuery(field={field}, feature={word}, function=LinearFunction)");
        if weight.to_bits() == 1.0_f32.to_bits() {
            clause
        } else {
            format!("({clause})^{}", java_float(*weight))
        }
    });
    let clauses: Vec<String> = clauses.collect();
    boosted(clauses.join(" "), query.boost)
}

#[cfg(test)]
mod tests;
