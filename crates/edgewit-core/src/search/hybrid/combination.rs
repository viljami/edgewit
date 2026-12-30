//! How the scores that the queries of a `hybrid` give a hit become one.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/normalization-processor/>

use crate::{error::IndexError, features::java_float};

/// `combination`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Combination {
    pub technique: Technique,
    /// `weights`: every query counts as much without any.
    pub weights: Vec<f32>,
}

/// `combination.technique`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Technique {
    #[default]
    ArithmeticMean,
    GeometricMean,
    HarmonicMean,
    /// The sum of the scores: those that ranks give.
    Rrf,
}

impl Technique {
    /// The technique called `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "arithmetic_mean" => Self::ArithmeticMean,
            "geometric_mean" => Self::GeometricMean,
            "harmonic_mean" => Self::HarmonicMean,
            "rrf" => Self::Rrf,
            _ => return None,
        })
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ArithmeticMean => "arithmetic_mean",
            Self::GeometricMean => "geometric_mean",
            Self::HarmonicMean => "harmonic_mean",
            Self::Rrf => "rrf",
        }
    }
}

impl Combination {
    /// The score of a hit that has `scores`, one of each query and 0 where the query did not keep it.
    #[must_use]
    pub fn score(&self, scores: &[f32]) -> f32 {
        let weighted = scores.iter().enumerate().map(|(query, score)| {
            let weight = self.weights.get(query).copied().unwrap_or(1.0);
            (*score, weight)
        });
        // A mean of products and one of reciprocals have nothing to do with a 0.
        let matched = weighted.clone().filter(|(score, _)| *score > 0.0);
        let sum =
            |values: &mut dyn Iterator<Item = f32>| values.fold(0.0_f32, |sum, one| sum + one);
        match self.technique {
            Technique::ArithmeticMean | Technique::Rrf => {
                let given = weighted.filter(|(score, _)| *score >= 0.0);
                let weights = sum(&mut given.clone().map(|(_, weight)| weight));
                let scores = sum(&mut given.map(|(score, weight)| score * weight));
                match self.technique {
                    _ if weights == 0.0 => 0.0,
                    Technique::Rrf => scores,
                    _ => scores / weights,
                }
            }
            Technique::GeometricMean => {
                let weights = sum(&mut matched.clone().map(|(_, weight)| weight));
                let logs = matched.fold(0.0_f32, |sum, (score, weight)| {
                    narrowed(f64::from(sum) + f64::from(weight) * f64::from(score).ln())
                });
                if weights == 0.0 {
                    0.0
                } else {
                    narrowed(f64::from(logs / weights).exp())
                }
            }
            Technique::HarmonicMean => {
                let weights = sum(&mut matched.clone().map(|(_, weight)| weight));
                let parts = sum(&mut matched.map(|(score, weight)| weight / score));
                if parts > 0.0 { weights / parts } else { 0.0 }
            }
        }
    }

    /// What an explanation calls it.
    #[must_use]
    pub fn shown(&self) -> String {
        let name = self.technique.name();
        if self.weights.is_empty() || self.technique == Technique::Rrf {
            return name.to_owned();
        }
        let weights: Vec<String> = self.weights.iter().copied().map(java_float).collect();
        format!("{name}, weights [{}]", weights.join(", "))
    }

    /// Checks that there are weights for `queries`, if there are any.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when there are more or fewer.
    pub fn check(&self, queries: usize) -> Result<(), IndexError> {
        let weights = self.weights.len();
        if weights == 0 || weights == queries {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "number of weights [{weights}] must match number of sub-queries [{queries}] in hybrid query"
        )))
    }
}

/// The nearest `f32`, as Java's cast gives it.
pub(super) fn narrowed(value: f64) -> f32 {
    crate::search::bm25::f32_of(value)
}
