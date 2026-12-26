//! Mean and deviation of a stream, in which older values count less.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Deviation {
    /// How much less a value counts with each one after it.
    discount: f64,
    weight: f64,
    squares: f64,
    sum: f64,
    count: u64,
}

impl Deviation {
    pub fn new(discount: f64) -> Self {
        Self {
            discount,
            ..Self::default()
        }
    }

    pub fn update(&mut self, value: f64) {
        let kept = 1.0 - self.discount;
        self.sum = self.sum * kept + value;
        self.squares = self.squares * kept + value * value;
        self.weight = self.weight * kept + 1.0;
        self.count += 1;
    }

    pub fn mean(&self) -> f64 {
        if self.weight <= 0.0 {
            return 0.0;
        }
        self.sum / self.weight
    }

    pub fn deviation(&self) -> f64 {
        if self.weight <= 0.0 {
            return 0.0;
        }
        let mean = self.sum / self.weight;
        (self.squares / self.weight - mean * mean).max(0.0).sqrt()
    }

    pub const fn count(&self) -> u64 {
        self.count
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.discount);
    }

    /// The mean of values `count` steps apart, less what they vary by.
    pub fn step(&self) -> f64 {
        let (mean, deviation) = (self.mean(), self.deviation());
        if deviation > 0.0 && deviation < mean / 2.0 {
            return mean - deviation * deviation / (2.0 * mean);
        }
        mean
    }

    pub fn update_whole(&mut self, value: i64) {
        self.update(value.as_());
    }
}
