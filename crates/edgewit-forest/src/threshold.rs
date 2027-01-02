//! From which score on a point is an anomaly, and how much of one.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{deviation::Deviation, numbers::narrow};

/// So many scores must be known.
const FEWEST: u64 = 10;
/// The threshold until then.
const INITIAL: f64 = 1.5;
/// The least threshold, and the mean score below which it is less.
const LEAST: f64 = 0.8;
const USUAL_MEAN: f64 = 0.9;
/// How many deviations from the mean are unusual.
const FACTOR: f64 = 3.0;
const LEAST_FACTOR: f64 = 2.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Threshold {
    /// Of the scores.
    scores: Deviation,
    /// Of the difference to the score before.
    changes: Deviation,
    /// How far scores are below the mean.
    lower: Deviation,
}

impl Threshold {
    /// `decay` is how much less a score counts with each after it, and `rate` how often there may be an anomaly.
    pub fn new(decay: f64, rate: f64) -> Self {
        Self {
            scores: Deviation::new(decay),
            changes: Deviation::new(rate),
            lower: Deviation::new(decay / 2.0),
        }
    }

    pub fn update(&mut self, score: f64, change: f64) {
        let score = score.min(2.0);
        let gap = self.scores.mean() - score;
        if gap > 0.0 {
            self.lower.update(gap);
        }
        self.scores.update(score);
        self.changes.update(change);
    }

    /// How much the known scores say, from 0 to 1.
    fn known(&self) -> f64 {
        let more: f64 = self.scores.count().saturating_sub(FEWEST).as_();
        let fewest: f64 = FEWEST.as_();
        (more / fewest).min(1.0)
    }

    /// How much scores vary in the long run. `is_series` says that a point has more than the newest values.
    fn varying(&self, is_series: bool) -> f64 {
        let all = self.scores.deviation();
        let lower = 2_f64.sqrt() * self.lower.deviation();
        if !is_series {
            return lower.min(all);
        }
        let changes = self.changes.deviation();
        0.5 * all.min(changes.max(lower)) + 0.5 * changes
    }

    /// The threshold for `score`, and how much of an anomaly it is, from 0 to 1. It may be low for a stream that
    /// `adjusts`.
    pub fn grade(&self, score: f64, is_series: bool, adjusts: bool) -> (f64, f64) {
        let is_ready = self.scores.count() >= FEWEST;
        let (mean, known) = (self.scores.mean(), self.known());
        let (mut factor, mut least) = (FACTOR, LEAST);
        if mean < USUAL_MEAN {
            factor = (mean * FACTOR / USUAL_MEAN).max(LEAST_FACTOR);
            if adjusts && known >= 1.0 {
                least = mean * LEAST / USUAL_MEAN;
            }
        }
        let spread = (factor - 1.0) * self.varying(is_series) + self.scores.deviation();
        let threshold = if is_ready {
            least.max(known * (mean + spread) + (1.0 - known) * INITIAL)
        } else {
            INITIAL
        };
        if score < threshold {
            return (threshold, 0.0);
        }
        let deviation = spread / factor;
        let surprise = if !is_ready {
            (score - LEAST) / LEAST
        } else if deviation > 0.0 {
            ((score - threshold) / deviation).min(factor) / factor
        } else {
            2.0
        };
        let surprise = f64::from(narrow(surprise.max(0.0)));
        let grade = ((surprise * 20.0).floor() / 16.0).min(1.0);
        if grade == 0.0 {
            return (score, 0.0);
        }
        (threshold, f64::from(narrow(grade)))
    }
}
