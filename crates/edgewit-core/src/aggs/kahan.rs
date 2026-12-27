//! A sum that keeps what rounding loses.

/// A sum with Kahan compensation, as OpenSearch's `CompensatedSum`.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Kahan {
    pub value: f64,
    delta: f64,
}

impl Kahan {
    /// Whether the sum is a whole number below 2^52 with nothing to compensate, so whole numbers add to it exactly.
    #[must_use]
    pub fn exact_whole(&self) -> bool {
        self.delta == 0.0 && self.value.fract() == 0.0 && self.value.abs() < 4_503_599_627_370_496.0
    }

    pub fn add(&mut self, x: f64) {
        if !x.is_finite() {
            self.value += x;
        } else if self.value.is_finite() {
            let corrected = x + self.delta;
            let updated = self.value + corrected;
            self.delta = corrected - (updated - self.value);
            self.value = updated;
        }
    }
}
