//! Splits the tokens of a sparse vector into those that weigh much and those that weigh little.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/neural-sparse-query-two-phase-processor/>

use num_traits::AsPrimitive;

use crate::error::IndexError;

/// Tokens and their weights.
type Weighed<T> = Vec<(T, f32)>;

/// Which tokens weigh much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    None,
    /// The heaviest, as many as the ratio says.
    TopK,
    /// The heaviest that make up no more than the ratio of the sum.
    AlphaMass,
    /// Those with at least the ratio of the heaviest.
    MaxRatio,
    /// Those with at least the ratio itself.
    AbsValue,
}

/// Which tokens weigh much, and the ratio for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prune {
    kind: Kind,
    ratio: f32,
}

impl Kind {
    /// The kind called `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for one that is none.
    pub fn named(name: &str) -> Result<Self, IndexError> {
        Ok(match name {
            "none" => Self::None,
            "top_k" => Self::TopK,
            "alpha_mass" => Self::AlphaMass,
            "max_ratio" => Self::MaxRatio,
            "abs_value" => Self::AbsValue,
            _ => {
                let why = format!("Unknown prune type: {name}");
                return Err(IndexError::illegal_argument(why));
            }
        })
    }

    const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TopK => "top_k",
            Self::AlphaMass => "alpha_mass",
            Self::MaxRatio => "max_ratio",
            Self::AbsValue => "abs_value",
        }
    }
}

impl Prune {
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a `ratio` that `kind` does not take.
    pub fn new(kind: Kind, ratio: f32) -> Result<Self, IndexError> {
        let (is_valid, rule) = match kind {
            Kind::None => (true, ""),
            Kind::TopK => (
                ratio > 0.0 && ratio.fract() == 0.0,
                "should be positive integer.",
            ),
            Kind::AlphaMass | Kind::MaxRatio => (
                (0.0..1.0).contains(&ratio),
                "should be in the range [0, 1).",
            ),
            Kind::AbsValue => (ratio >= 0.0, "should be non-negative."),
        };
        if is_valid {
            return Ok(Self { kind, ratio });
        }
        let kind = kind.name();
        let why =
            format!("Illegal prune_ratio {ratio:.6} for prune_type: {kind}. prune_ratio {rule}");
        Err(IndexError::illegal_argument(why))
    }

    /// Whether a search stays as it is, whatever its tokens.
    #[must_use]
    pub const fn is_idle(self) -> bool {
        self.ratio == 0.0
    }

    /// Those of `tokens` that weigh much, and the others.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a weight that is not above 0.
    pub fn split<T>(self, tokens: Weighed<T>) -> Result<(Weighed<T>, Weighed<T>), IndexError> {
        if tokens.iter().any(|(_, weight)| *weight <= 0.0) {
            return Err(IndexError::illegal_argument(
                "Pruned values must be positive",
            ));
        }
        let Self { kind, ratio } = self;
        let most = tokens.iter().map(|(_, weight)| *weight).fold(0.0, f32::max);
        let sum: f64 = tokens.iter().map(|(_, weight)| f64::from(*weight)).sum();
        let sum: f32 = sum.as_();
        let mut tokens = tokens;
        if matches!(kind, Kind::TopK | Kind::AlphaMass) {
            tokens.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        let (mut count, mut mass) = (0.0_f32, 0.0_f32);
        Ok(tokens.into_iter().partition(|(_, weight)| {
            count += 1.0;
            mass += weight;
            match kind {
                Kind::None => true,
                Kind::TopK => count <= ratio,
                Kind::AlphaMass => mass <= ratio * sum,
                Kind::MaxRatio => *weight >= ratio * most,
                Kind::AbsValue => *weight >= ratio,
            }
        }))
    }
}

#[cfg(test)]
mod tests;
