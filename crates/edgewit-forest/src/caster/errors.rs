//! How far forecasts were from what came.

use std::collections::VecDeque;

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use super::Ranges;
use crate::{deviation::Deviation, numbers::count};

/// How often a number may be out of its range.
const OUTSIDE: f64 = 0.1;
/// So many forecasts for each row ahead are needed to know how wrong they are.
const FEWEST: usize = 10;
/// How many deviations wide a range is.
const WIDTH: f64 = 1.3;

/// Of the forecasts of one number, a fixed number of rows ahead.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Error {
    /// How often the number was in its range.
    inside: Deviation,
    /// How much it was more, and less, than foreseen.
    more: Deviation,
    less: Deviation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Errors {
    /// How many numbers a row has.
    width: usize,
    horizon: usize,
    /// The newest first.
    forecasts: VecDeque<Ranges>,
    /// How many forecasts there were.
    made: u64,
    places: Vec<Error>,
    /// How far from a forecast the numbers may be.
    usual: Ranges,
}

impl Errors {
    pub fn new(width: usize, sample: usize, horizon: usize) -> Self {
        let places = width * horizon;
        let decay = 1.0 / count(sample.max(2 * horizon));
        let error = Error {
            inside: Deviation::new(decay),
            more: Deviation::new(decay),
            less: Deviation::new(decay),
        };
        let none = vec![0.0; places];
        Self {
            width,
            horizon,
            forecasts: VecDeque::new(),
            made: 0,
            places: vec![error; places],
            usual: Ranges {
                values: none.clone(),
                upper: none.clone(),
                lower: none,
            },
        }
    }

    pub const fn usual(&self) -> &Ranges {
        &self.usual
    }

    /// Remembers a forecast.
    pub fn expect(&mut self, ranges: Ranges) {
        self.forecasts.truncate(self.horizon - 1);
        self.forecasts.push_front(ranges);
        self.made += 1;
    }

    /// Compares the forecasts with the `values` that came, which vary by `spreads`.
    pub fn learn(&mut self, values: &[f64], spreads: &[f64]) {
        if self.made == 0 {
            return;
        }
        let ahead = self.places.chunks_mut(self.width);
        for (ahead, (errors, forecast)) in ahead.zip(&self.forecasts).enumerate() {
            for (at, (error, value)) in errors.iter_mut().zip(values).enumerate() {
                let at = ahead * self.width + at;
                let inside = f64::from(forecast.lower[at])..=f64::from(forecast.upper[at]);
                let is_inside = inside.contains(value);
                error.inside.update(f64::from(u8::from(is_inside)));
                let gap = value - f64::from(forecast.values[at]);
                error.more.update(if gap >= 0.0 { gap } else { 0.0 });
                error.less.update(if gap >= 0.0 { 0.0 } else { gap });
            }
        }
        self.measure(spreads);
    }

    /// Finds out how far from a forecast the numbers may be.
    fn measure(&mut self, spreads: &[f64]) {
        let made: f64 = self.made.as_();
        let known = made / count(FEWEST * self.horizon);
        let spreads = spreads.iter().cycle();
        for (at, (error, spread)) in self.places.iter().zip(spreads).enumerate() {
            let spread: f32 = spread.as_();
            let wide = |gaps: &Deviation| -> f32 {
                if known < 1.0 {
                    return spread;
                }
                let gap = gaps.deviation();
                if known < 2.0 {
                    return ((2.0 - known) * f64::from(spread) + (known - 1.0) * gap).as_();
                }
                gap.as_()
            };
            let (mut more, mut less) = (wide(&error.more), wide(&error.less));
            let inside = error.inside.mean();
            if inside < 1.0 - OUTSIDE {
                let times: f32 = (1.0 / (inside + 0.1)).max(1.0).as_();
                more *= times;
                less *= times;
            }
            let mean: f32 = (error.more.mean() + error.less.mean()).as_();
            let part = |wide: f32| -> f32 { (WIDTH * f64::from(wide)).as_() };
            self.usual.values[at] = mean;
            self.usual.upper[at] = mean + part(more);
            self.usual.lower[at] = mean - part(less);
        }
    }
}
