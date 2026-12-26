//! How the score of a feature is brought to the scale that a model learned with.

use serde_json::{Value, json};

use crate::{Refusal, fields::Fields};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Normalizer {
    Standard { mean: f32, deviation: f32 },
    MinMax { least: f32, most: f32 },
}

impl Normalizer {
    /// Reads `{"standard": {…}}` or `{"min_max": {…}}`.
    ///
    /// # Errors
    ///
    /// There is not exactly one of them, or its numbers cannot be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let kinds = Fields::of("feature_normalizers", body, &["standard", "min_max"])?;
        match (kinds.get("standard"), kinds.get("min_max")) {
            (Some(standard), None) => Self::standard(standard),
            (None, Some(min_max)) => Self::min_max(min_max),
            (Some(_), Some(_)) => Err(Refusal::bad("Multiple feature normalizers detected ")),
            (None, None) => Err(Refusal::bad(
                "A feature normalizer needs [standard] or [min_max]",
            )),
        }
    }

    fn standard(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of("standard", body, &["mean", "standard_deviation"])?;
        let deviation = fields.number("standard_deviation")?.unwrap_or_default();
        if deviation <= 0.0 {
            return Err(Refusal::bad(format!(
                "Standard Deviation Must Be Positive.  You passed: {deviation:?}"
            )));
        }
        Ok(Self::Standard {
            mean: fields.number("mean")?.unwrap_or_default(),
            deviation,
        })
    }

    fn min_max(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of("min_max", body, &["minimum", "maximum"])?;
        let least = fields.number("minimum")?.unwrap_or_default();
        let most = fields.number("maximum")?.unwrap_or(f32::MAX);
        if least < 0.0 {
            return Err(Refusal::bad(format!("Minimum {least:?} must be positive")));
        }
        if least >= most {
            return Err(Refusal::bad(format!(
                "Minimum {least:?} must be smaller than than maximum"
            )));
        }
        Ok(Self::MinMax { least, most })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        match self {
            Self::Standard { mean, deviation } => {
                json!({"standard": {"mean": mean, "standard_deviation": deviation}})
            }
            Self::MinMax { least, most } => json!({"min_max": {"minimum": least, "maximum": most}}),
        }
    }

    #[must_use]
    pub fn apply(&self, value: f32) -> f32 {
        match self {
            Self::Standard { mean, deviation } => (value - mean) / deviation,
            Self::MinMax { least, most } => (value - least) / (most - least),
        }
    }
}

#[cfg(test)]
mod tests;
