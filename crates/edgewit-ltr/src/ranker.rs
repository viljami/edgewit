//! What turns the scores of the features of a document into one.

use std::collections::HashMap;

use serde_json::Value;

use crate::{Refusal, fields::Fields, model::Definition, normalizer::Normalizer, set::FeatureSet};
use ranklib::Learned;
use trees::Trees;

mod ranklib;
mod trees;
mod xgboost;

/// A model that is ready to rank.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranker {
    kind: Kind,
    /// Those of the features at some places of the set.
    normalizers: Vec<(usize, Normalizer)>,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// The sum of the scores, each times its weight.
    Linear(Vec<f32>),
    XgBoost {
        trees: Trees,
        /// Whether the sum is brought between 0 and 1.
        is_logistic: bool,
        missing_as_zero: bool,
    },
    RankLib(Learned),
}

impl Ranker {
    /// The sum of the scores of `size` features.
    #[must_use]
    pub fn sum(size: usize) -> Self {
        Self {
            kind: Kind::Linear(vec![1.0; size]),
            normalizers: Vec::new(),
        }
    }

    /// Reads `text`, a model that `RankLib` wrote, over `size` features.
    ///
    /// # Errors
    ///
    /// It is no such model, or is about more features.
    pub fn ranklib(text: &str, size: usize) -> Result<Self, Refusal> {
        Ok(Self {
            kind: Kind::RankLib(Learned::parse(text, size)?),
            normalizers: Vec::new(),
        })
    }

    /// Reads the `definition` of a model over the features of `set`.
    pub(crate) fn parse(set: &FeatureSet, definition: &Definition) -> Result<Self, Refusal> {
        let places = set.places();
        let kind = match definition.kind.as_str() {
            "model/linear" => linear(&places, &json(&definition.definition)?)?,
            "model/xgboost+json" => xgboost::dumped(&places, &json(&definition.definition)?)?,
            "model/xgboost+json+raw" => xgboost::raw(&places, &json(&definition.definition)?)?,
            "model/ranklib" => {
                let Value::String(text) = &definition.definition else {
                    return Err(Refusal::bad("A model of RankLib is a text"));
                };
                Kind::RankLib(Learned::parse(text, set.features.len())?)
            }
            other => {
                return Err(Refusal::bad(format!(
                    "Unsupported LtrRanker format/type [{other}]"
                )));
            }
        };
        let normalizers = definition.normalizers.iter();
        let normalizers = normalizers.map(|(name, normalizer)| {
            let place = places.get(name.as_str()).ok_or_else(|| {
                let reason = format!("Feature {name} not found in feature set {}", set.name);
                Refusal::new("exception", reason)
            })?;
            Ok((*place, *normalizer))
        });
        Ok(Self {
            kind,
            normalizers: normalizers.collect::<Result<_, _>>()?,
        })
    }

    /// What `explain` calls it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match &self.kind {
            Kind::Linear(_) => "linear",
            Kind::XgBoost { .. } => "naive_additive_decision_tree",
            Kind::RankLib(learned) => learned.name(),
        }
    }

    /// The score of a feature that a document does not match.
    #[must_use]
    pub fn missing(&self) -> f32 {
        match self.kind {
            Kind::XgBoost {
                missing_as_zero: false,
                ..
            } => f32::NAN,
            _ => 0.0,
        }
    }

    /// The score of a document whose features have the scores `features`, one for each of the set.
    #[must_use]
    pub fn score(&self, features: &mut [f32]) -> f32 {
        for (place, normalizer) in &self.normalizers {
            features[*place] = normalizer.apply(features[*place]);
        }
        match &self.kind {
            Kind::Linear(weights) => {
                let parts = weights.iter().zip(features.iter());
                parts.fold(0.0, |sum, (weight, score)| sum + weight * score)
            }
            Kind::XgBoost {
                trees, is_logistic, ..
            } => {
                let sum = trees.sum(features);
                if *is_logistic { sigmoid(sum) } else { sum }
            }
            Kind::RankLib(learned) => {
                for score in features.iter_mut().filter(|score| score.is_nan()) {
                    *score = 0.0;
                }
                learned.score(features)
            }
        }
    }
}

fn sigmoid(value: f32) -> f32 {
    use num_traits::AsPrimitive;
    (1.0 / (1.0 + (-f64::from(value)).exp())).as_()
}

/// The JSON of a definition, which may be in a text.
fn json(definition: &Value) -> Result<Value, Refusal> {
    match definition {
        Value::String(text) => serde_json::from_str(text)
            .map_err(|err| Refusal::bad("Cannot parse model").because(&err)),
        value => Ok(value.clone()),
    }
}

fn linear(places: &HashMap<&str, usize>, definition: &Value) -> Result<Kind, Refusal> {
    let mut weights = vec![0.0; places.len()];
    let Value::Object(given) = definition else {
        return Err(Refusal::parsing("Expected start object"));
    };
    let fields = Fields::some_of("linear", definition)?;
    for (name, weight) in given {
        let Some(place) = places.get(name.as_str()) else {
            return Err(Refusal::parsing(format!("Feature [{name}] is unknown.")));
        };
        if !weight.is_number() {
            return Err(Refusal::parsing(format!("Expected a float for [{name}]")));
        }
        weights[*place] = fields.number(name)?.unwrap_or_default();
    }
    Ok(Kind::Linear(weights))
}

#[cfg(test)]
mod tests;
