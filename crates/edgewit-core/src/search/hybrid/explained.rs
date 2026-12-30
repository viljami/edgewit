//! `hybrid_score_explanation`: how the scores of the queries of a `hybrid` became that of a hit, around what each query
//! says of its own.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/explanation-processor/>

use std::collections::HashMap;

use serde_json::{Value, json};

use super::Fusion;
use crate::search::{collect::Hit, explain::COMBINED, sort::score_value};

/// What the scores of the hits are made of; nothing unless the search pipeline explains them.
#[derive(Debug, Default)]
pub struct Parts {
    normalization: String,
    combination: String,
    /// The comparable scores of a hit, one of each query, by its target and its id across the shard.
    scores: HashMap<(usize, u64), Vec<f32>>,
}

impl Parts {
    /// What `fusion` made its scores of.
    pub(super) fn of(fusion: &Fusion, scores: HashMap<(usize, u64), Vec<f32>>) -> Self {
        if !fusion.explains {
            return Self::default();
        }
        Self {
            normalization: format!("{} normalization of:", fusion.normalization.shown()),
            combination: format!("{} combination of:", fusion.combination.shown()),
            scores,
        }
    }

    /// Says that the hits have a score of `least` or more.
    pub(super) fn at_least(&mut self, least: f32) {
        if let Some(name) = self.combination.strip_suffix(':') {
            self.combination = format!("{name} [filtered by min_score: {least:.4}]:");
        }
    }

    /// Puts into the explanations of `hits`, which are `shown`, what their scores are made of.
    pub fn explain_all(&self, hits: &[Hit], has_scores: bool, shown: &mut [Value]) {
        for (hit, shown) in hits.iter().zip(shown) {
            let score = has_scores.then_some(hit.score);
            self.explain((hit.target, hit.global), score, shown);
        }
    }

    /// Puts what the `score` of a `hit` is made of into its explanation in `shown`, if it has one.
    pub fn explain(&self, hit: (usize, u64), score: Option<f32>, shown: &mut Value) {
        let explanation = shown.get_mut("_explanation");
        let Some((parts, explanation)) = self.scores.get(&hit).zip(explanation) else {
            return;
        };
        let Some(own) = combined(explanation) else {
            return;
        };
        let details: Vec<Value> = own
            .iter()
            .zip(parts)
            .filter(|(own, _)| own["value"].as_f64().is_some_and(|value| value > 0.0))
            .map(|(own, part)| {
                json!({
                    "value": score_value(*part),
                    "description": self.normalization,
                    "details": [own],
                })
            })
            .collect();
        *explanation = json!({
            "value": score_value(score.unwrap_or(0.0)),
            "description": self.combination,
            "details": details,
        });
    }
}

/// What each query of the `hybrid` in `explanation` says.
fn combined(explanation: &Value) -> Option<&Vec<Value>> {
    let details = explanation["details"].as_array()?;
    if explanation["description"] == COMBINED {
        return Some(details);
    }
    details.iter().find_map(combined)
}
