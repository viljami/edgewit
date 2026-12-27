//! How far values may be from others without that being unusual.

use serde::{Deserialize, Serialize};

use crate::{judge::Asked, numbers::count};

/// Differences that are less than this part of a value may come from how it is kept.
const PRECISION: f64 = 1e-3;

/// By stream, how far a value may be from the expected one: so much, or so much of the value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ignored {
    pub above: Vec<f64>,
    pub below: Vec<f64>,
    pub above_ratio: Vec<f64>,
    pub below_ratio: Vec<f64>,
}

impl Ignored {
    #[must_use]
    pub fn none(streams: usize) -> Self {
        let none = vec![0.0; streams];
        Self {
            above: none.clone(),
            below: none.clone(),
            above_ratio: none.clone(),
            below_ratio: none,
        }
    }
}

pub struct Usual<'a> {
    pub asked: &'a Asked<'a>,
    pub ignored: &'a Ignored,
}

impl Usual<'_> {
    /// Whether all of `point` is so near to what is usual that it may come from how numbers are kept.
    pub fn is_noise(&self, point: &[f32]) -> bool {
        let Asked {
            width,
            scales,
            shifts,
            ..
        } = *self.asked;
        point.iter().enumerate().all(|(at, value)| {
            let (scale, shift) = (scales[at % width], shifts[at % width]);
            f64::from(value.abs()) * scale <= PRECISION * (1.0 + shift.abs())
        })
    }

    /// How much the values of `stream` change from the row at `start` on.
    fn change(&self, start: usize, stream: usize) -> f64 {
        let (point, width) = (self.asked.point, self.asked.width);
        let values: Vec<f64> = point[start + stream..]
            .iter()
            .step_by(width)
            .map(|value| f64::from(*value))
            .collect();
        if values.len() < 2 {
            return 0.0;
        }
        let changes = values.windows(2).map(|pair| (pair[0] - pair[1]).abs());
        changes.sum::<f64>() / count(values.len() - 1)
    }

    /// By stream, how far the value in the row at `start` may be below and above another.
    pub fn gaps(&self, start: usize) -> Vec<(f64, f64)> {
        let Asked {
            point,
            width,
            scales,
            shifts,
            noise,
            ..
        } = *self.asked;
        let gaps = (0..width).map(|at| {
            let (scale, shift) = (scales[at], shifts[at]);
            let value = (scale * f64::from(point[start + at]) + shift).abs();
            let rounded = if shift == 0.0 {
                0.0
            } else {
                PRECISION * (scale + shift.abs())
            };
            let gap = (scale * self.change(start, at)).max(noise[at]) + rounded + PRECISION;
            let ignored = self.ignored;
            let below = ignored.below[at].max(ignored.below_ratio[at] * value);
            let above = ignored.above[at].max(ignored.above_ratio[at] * value);
            (below.max(gap), above.max(gap))
        });
        gaps.collect()
    }

    /// Whether the row at `start` is as near to that of `other` as the `gaps` say.
    pub fn is_within(&self, gaps: &[(f64, f64)], start: usize, other: &[f32]) -> bool {
        gaps.iter().enumerate().all(|(at, (below, above))| {
            let scale = self.asked.scales[at];
            let value = scale * f64::from(self.asked.point[start + at]);
            let other = scale * f64::from(other[start + at]);
            value >= other - below && value <= other + above
        })
    }
}
