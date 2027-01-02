//! Says how a stream goes on.

mod errors;

use serde::{Deserialize, Serialize};

use self::errors::Errors;
use crate::{
    detector::{Detector, Settings},
    deviation::Deviation,
    stream::Fill,
};

/// What is to come: for each row all the numbers, row after row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ranges {
    pub values: Vec<f32>,
    /// What they will rarely be above.
    pub upper: Vec<f32>,
    /// What they will rarely be below.
    pub lower: Vec<f32>,
}

impl Ranges {
    /// Stretches the numbers at `at` by `times`, then moves them by `shift`.
    pub(crate) fn place(&mut self, at: usize, times: f32, shift: f32) {
        let value = self.values[at] * times;
        let upper = (self.upper[at] * times).max(value);
        let lower = (self.lower[at] * times).min(value);
        let value = value + shift;
        self.values[at] = value;
        self.upper[at] = (upper + shift).max(value);
        self.lower[at] = (lower + shift).min(value);
    }

    /// Makes the last ranges wide enough for `errors`.
    fn widen(&mut self, errors: &Self) {
        for (at, value) in self.values.iter().enumerate() {
            self.upper[at] = self.upper[at].max(value + errors.upper[at]).min(f32::MAX);
            self.lower[at] = self.lower[at].min(value + errors.lower[at]).max(f32::MIN);
        }
    }
}

/// A detector that also forecasts, and learns how wrong its forecasts are.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Caster {
    detector: Detector,
    /// Where the numbers drift to, which `detector` leaves out when it is written.
    drifts: Vec<Deviation>,
    errors: Errors,
    horizon: usize,
}

/// What a caster says after a row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cast {
    /// How unusual the row is, as [`Said::score`](crate::Said::score).
    pub score: f64,
    /// How sure the caster is, from 0 to 1.
    pub confidence: f64,
    /// `None` as long as too little is known.
    pub ranges: Option<Ranges>,
}

impl Caster {
    /// A caster of the next `horizon` rows. None of its values may be missing, whatever `settings` say of that.
    #[must_use]
    pub fn new(settings: Settings, horizon: usize) -> Self {
        let errors = Errors::new(settings.width, settings.sample, horizon);
        let ready_after = settings.rows.max(settings.fewest);
        let settings = Settings {
            fill: Fill::Nothing,
            ..settings
        };
        let detector = Detector::ready_after(settings, ready_after);
        Self {
            drifts: detector.drifts(),
            detector,
            errors,
            horizon,
        }
    }

    /// How many rows were learnt.
    #[must_use]
    pub const fn seen(&self) -> u64 {
        self.detector.seen()
    }

    /// Takes less memory until the next row.
    pub fn rest(&mut self) {
        self.detector.rest();
    }

    /// Learns the `values` at `time`, and says what comes after them.
    pub fn next(&mut self, time: i64, values: &[f64]) -> Cast {
        self.detector.set_drifts(&self.drifts);
        let said = self.detector.learn(time, values, false);
        self.drifts = self.detector.drifts();
        let ranges = self.detector.foresee(self.horizon).map(|mut ranges| {
            self.errors.learn(values, &self.detector.spreads());
            ranges.widen(self.errors.usual());
            self.errors.expect(ranges.clone());
            ranges
        });
        Cast {
            score: said.score,
            confidence: said.confidence,
            ranges,
        }
    }
}
