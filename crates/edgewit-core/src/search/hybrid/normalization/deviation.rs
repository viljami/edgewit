//! How far a score is from the mean, in standard deviations.

use super::LEAST;
use crate::search::hybrid::combination::narrowed;

/// The scores of one query.
#[derive(Debug)]
pub struct Deviation {
    mean: f32,
    /// One standard deviation.
    step: f32,
    least: f32,
    most: f32,
}

impl Deviation {
    /// What `scores` have in common, computed step by step as Commons Math does, so the last digit is the same.
    pub fn of(scores: impl Iterator<Item = f32> + Clone) -> Self {
        let values = scores.map(f64::from);
        let count: f64 = values.clone().map(|_| 1.0).sum();
        let first = values.clone().sum::<f64>() / count;
        let mean = first + values.clone().map(|value| value - first).sum::<f64>() / count;
        let away = values.clone().map(|value| value - mean);
        let squares: f64 = away.clone().map(|value| value * value).sum();
        let rest: f64 = away.sum();
        let variance = if count > 1.0 {
            (squares - rest * rest / count) / (count - 1.0)
        } else {
            0.0
        };
        Self {
            mean: narrowed(mean),
            step: narrowed(variance.sqrt()),
            least: narrowed(values.clone().fold(f64::INFINITY, f64::min)),
            most: narrowed(values.fold(f64::NEG_INFINITY, f64::max)),
        }
    }

    pub fn normalized(&self, score: f32) -> f32 {
        if score.total_cmp(&self.mean).is_eq() {
            self.most
        } else if self.step == 0.0 {
            self.least
        } else {
            let away = (score - self.mean) / self.step;
            if away <= 0.0 { LEAST } else { away }
        }
    }
}
