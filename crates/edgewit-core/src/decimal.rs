//! The two types that keep fewer digits than `float`: `half_float` in 16 bits, and `scaled_float` as a whole number of
//! steps (ADR 0176). Both are indexed as the `f64` that OpenSearch's doc values give back.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/numeric/>

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

/// The most a `half_float` holds; what rounds to more is infinite.
const HALF_LIMIT: f64 = 65_536.0;

/// `value` as a `half_float` holds it: 11 significant bits, the nearest, or of two as near the even one. `None` when that
/// is no finite number.
#[must_use]
pub fn half(value: f32) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let biased: i32 = (value.abs().to_bits() >> 23).as_();
    let step = 2_f64.powi((biased - 127).max(-14) - 10);
    let rounded = (f64::from(value) / step).round_ties_even() * step;
    (rounded.abs() < HALF_LIMIT).then_some(rounded)
}

/// How many steps a `scaled_float` has in 1: its `scaling_factor`, by its bits so that it compares and is kept exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Factor(u64);

impl Default for Factor {
    fn default() -> Self {
        Self(1_f64.to_bits())
    }
}

impl Factor {
    /// `None` when `factor` is not above 0, or infinite.
    #[must_use]
    pub fn new(factor: f64) -> Option<Self> {
        (factor.is_finite() && factor > 0.0).then_some(Self(factor.to_bits()))
    }

    #[must_use]
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }

    /// The steps in `value`: Java's `Math.round`, which rounds a half up and stops at the ends of a long.
    #[must_use]
    pub fn steps(self, value: f64) -> i64 {
        let scaled = value * self.get();
        let whole = scaled.floor();
        let up = if scaled - whole >= 0.5 { 1.0 } else { 0.0 };
        (whole + up).as_()
    }

    /// `value` as doc values give it back.
    #[must_use]
    pub fn round(self, value: f64) -> f64 {
        let steps: f64 = self.steps(value).as_();
        steps * (1.0 / self.get())
    }

    /// `value` as `fields` shows it, which OpenSearch divides instead.
    #[must_use]
    pub fn shown(self, value: f64) -> f64 {
        let steps: f64 = self.steps(value).as_();
        steps / self.get()
    }
}

#[cfg(test)]
mod tests;
