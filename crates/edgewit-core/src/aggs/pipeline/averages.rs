//! `moving_avg`: the average of the buckets before each one by a model, and what it says about the buckets to come.

use edgewit_painless::moving::{self, Season, Unfit};
use num_traits::AsPrimitive;

use super::parent::Column;
use crate::{
    error::{ErrorKind, IndexError},
    stop,
};

/// What a `moving_avg` asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingAvg {
    pub model: Model,
    /// How many values the model knows.
    pub window: usize,
    /// How many buckets it foretells.
    pub predict: usize,
    /// Whether the numbers of the model are fitted to the values first.
    pub fits: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    Simple,
    Linear,
    Ewma { alpha: f64 },
    Holt { alpha: f64, beta: f64 },
    HoltWinters(Season),
}

/// What a model says about the buckets of a histogram.
#[derive(Debug, Default)]
pub struct Averages {
    /// Before each bucket.
    pub before: Column,
    /// After the last bucket with a value.
    pub coming: Vec<f64>,
    /// The place of that bucket.
    pub last: Option<usize>,
}

impl MovingAvg {
    /// The averages of `values`, those of the buckets.
    ///
    /// # Errors
    ///
    /// Java's exceptions for a season that does not fit the values, and those of [`stop::check`].
    pub fn run(&self, values: &[Option<f64>]) -> Result<Averages, IndexError> {
        let known = |value: &Option<f64>| value.filter(|value| !value.is_nan());
        let all: Vec<f64> = values.iter().filter_map(known).collect();
        let model = if self.fits {
            self.fitted(&all)?
        } else {
            self.model
        };
        let mut count = 0_usize;
        let mut before = Vec::with_capacity(values.len());
        for value in values {
            if known(value).is_none() {
                before.push(None);
                continue;
            }
            stop::check()?;
            let seen = &all[count.saturating_sub(self.window)..count];
            count += 1;
            before.push(if model.can_tell(seen.len()) {
                model.forecast(seen, 1)?.first().copied()
            } else {
                None
            });
        }
        let seen = &all[count.saturating_sub(self.window)..];
        let coming = match self.predict {
            0 => Vec::new(),
            predict if seen.is_empty() => vec![f64::NAN; predict],
            predict => model.forecast(seen, predict)?,
        };
        let last = values.iter().rposition(|value| known(value).is_some());
        Ok(Averages {
            before,
            coming,
            last,
        })
    }

    /// The model with the numbers that foretell the last window of `values` best from the one before it, found by
    /// simulated annealing as in OpenSearch; the model as it is for less than two windows.
    fn fitted(&self, values: &[f64]) -> Result<Model, IndexError> {
        let Some(from) = values.len().checked_sub(self.window.saturating_mul(2)) else {
            return Ok(self.model);
        };
        let (train, test) = values[from..].split_at(self.window);
        let cost = |model: Model| -> Result<f64, IndexError> {
            let foretold = model.forecast(train, test.len())?;
            let off = test.iter().zip(foretold).map(|(is, was)| (is - was).abs());
            Ok(off.sum())
        };
        let mut random = Random(0);
        let mut kept = (self.model, cost(self.model)?);
        let mut best = kept;
        let mut heat = 1.0;
        while heat > 0.0001 {
            stop::check()?;
            for _ in 0..100 {
                let model = kept.0.neighbor(&mut random);
                let new = cost(model)?;
                let chance = if new < kept.1 {
                    1.0
                } else {
                    (-(new - kept.1) / heat).exp()
                };
                if chance > random.next_number() {
                    kept = (model, new);
                    if new < best.1 {
                        best = kept;
                    }
                }
            }
            heat *= 0.9;
        }
        Ok(best.0)
    }
}

impl Model {
    /// The Java class of a model that has no numbers to fit.
    pub fn fixed(self) -> Option<&'static str> {
        match self {
            Self::Simple => Some("SimpleModel"),
            Self::Linear => Some("LinearModel"),
            Self::Ewma { .. } | Self::Holt { .. } | Self::HoltWinters(_) => None,
        }
    }

    /// Whether it says something after `count` values.
    fn can_tell(self, count: usize) -> bool {
        match self {
            Self::HoltWinters(season) => {
                let needed = i64::from(season.period.wrapping_mul(2));
                i64::try_from(count).is_ok_and(|count| count >= needed)
            }
            _ => count > 0,
        }
    }

    /// The next `count` values after `values`, oldest first.
    fn forecast(self, values: &[f64], count: usize) -> Result<Vec<f64>, IndexError> {
        Ok(match self {
            Self::Simple => vec![moving::unweighted_avg(values); count],
            Self::Linear => vec![moving::linear_weighted_avg(values); count],
            Self::Ewma { alpha } => vec![moving::ewma(values, alpha); count],
            Self::Holt { alpha, beta } => moving::holt_forecast(values, alpha, beta, count),
            Self::HoltWinters(season) => season.forecast(values, count).map_err(unfit)?,
        })
    }

    /// The model with another value for one of its numbers.
    fn neighbor(self, random: &mut Random) -> Self {
        let new = random.next_number();
        let place = random.next_number();
        match self {
            Self::Simple | Self::Linear => self,
            Self::Ewma { .. } => Self::Ewma { alpha: new },
            Self::Holt { alpha, .. } if place >= 0.5 => Self::Holt { alpha, beta: new },
            Self::Holt { beta, .. } => Self::Holt { alpha: new, beta },
            Self::HoltWinters(mut season) => {
                let number = if place < 1.0 / 3.0 {
                    &mut season.alpha
                } else if place < 2.0 / 3.0 {
                    &mut season.beta
                } else {
                    &mut season.gamma
                };
                *number = new;
                Self::HoltWinters(season)
            }
        }
    }
}

fn unfit(Unfit(class, why): Unfit) -> IndexError {
    let kind = match class {
        "ArithmeticException" => ErrorKind::ArithmeticException,
        "ArrayIndexOutOfBoundsException" => ErrorKind::ArrayIndexOutOfBoundsException,
        _ => ErrorKind::IllegalArgumentException,
    };
    IndexError::of(kind, why)
}

/// `SplitMix64`. It starts at the same number each time, so that a search has one answer.
struct Random(u64);

impl Random {
    /// From 0 to less than 1.
    fn next_number(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let number: f64 = ((bits ^ (bits >> 31)) >> 11).as_();
        number / 9_007_199_254_740_992.0
    }
}

#[cfg(test)]
mod tests;
