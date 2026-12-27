//! How much each dimension of a point adds to its score.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blame {
    /// By dimension: for being too high, and too low.
    sides: Vec<(f64, f64)>,
}

impl Blame {
    pub fn none(dimensions: usize) -> Self {
        Self {
            sides: vec![(0.0, 0.0); dimensions],
        }
    }

    pub fn fill(&mut self, side: f64) {
        self.sides.fill((side, side));
    }

    pub fn set(&mut self, new: impl Fn(usize) -> (f64, f64)) {
        self.update(|dimension, _| new(dimension));
    }

    pub fn update(&mut self, new: impl Fn(usize, (f64, f64)) -> (f64, f64)) {
        for (dimension, sides) in self.sides.iter_mut().enumerate() {
            *sides = new(dimension, *sides);
        }
    }

    pub fn add(&mut self, other: &Self) {
        self.update(|dimension, (high, low)| {
            let (more_high, more_low) = other.sides[dimension];
            (high + more_high, low + more_low)
        });
    }

    pub fn len(&self) -> usize {
        self.sides.len()
    }

    /// What `dimension` adds.
    pub fn of(&self, dimension: usize) -> f64 {
        let (high, low) = self.sides[dimension];
        high + low
    }

    /// The score.
    pub fn sum(&self) -> f64 {
        self.sides.iter().map(|(high, low)| high + low).sum()
    }

    pub fn scale(&mut self, by: f64) {
        self.update(|_, (high, low)| (high * by, low * by));
    }

    /// Makes `sum` the score.
    pub fn scale_to(&mut self, sum: f64) {
        let old = self.sum();
        if old > 0.0 {
            self.scale(sum / old);
        }
    }

    /// How far the dimensions from `first` on are from those of `other`.
    pub fn distance(&self, other: &Self, first: usize) -> f64 {
        let sides = self.sides.iter().zip(&other.sides).skip(first);
        let gaps = sides.map(|(a, b)| (a.0 - b.0).abs() + (a.1 - b.1).abs());
        gaps.sum()
    }
}

#[cfg(test)]
mod tests;
