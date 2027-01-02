//! Watches a stream of numbers for what is unusual.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{
    caster::Ranges,
    deviation::Deviation,
    forest::{Forest, Plan},
    judge::{Asked, Cause, Ignored, Judge, Verdict},
    numbers::count,
    stream::{Fill, Row, Stream},
};

/// What a detector is made with.
#[derive(Debug, Clone)]
pub struct Settings {
    /// How many numbers the stream has at a time.
    pub width: usize,
    /// How many rows are looked at together.
    pub rows: usize,
    /// How much less a row counts with each one after it.
    pub decay: f64,
    /// What stands in for numbers that are missing.
    pub fill: Fill,
    /// Differences that are no anomaly.
    pub ignored: Ignored,
    /// Where the trees start from: with the same seed, the same rows have the same anomalies.
    pub seed: i64,
    pub trees: usize,
    /// How many points each tree keeps.
    pub sample: usize,
    /// How many rows it takes at least before anything is said.
    pub fewest: usize,
    /// How often a row may be an anomaly.
    pub rate: f64,
}

impl Settings {
    /// What OpenSearch's detectors have for a stream of `width` numbers whose last `rows` are looked at together.
    #[must_use]
    pub fn new(width: usize, rows: usize) -> Self {
        Self {
            width,
            rows,
            decay: 0.0001,
            fill: Fill::Previous,
            ignored: Ignored::none(width),
            seed: 0,
            trees: 50,
            sample: 256,
            fewest: 32,
            rate: 0.005,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Detector {
    stream: Stream,
    forest: Forest,
    judge: Judge,
    width: usize,
    decay: f64,
}

/// What a detector says of a row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// How unusual the row is: 0 as long as too little is known, about 1 for a usual one, and more for others.
    pub score: f64,
    /// How sure the detector is, from 0 to 1.
    pub confidence: f64,
    /// The score from which on a row may be an anomaly.
    pub threshold: f64,
    /// How many rows were learnt before this one.
    pub seen: u64,
    pub anomaly: Option<Anomaly>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Anomaly {
    /// How much of one it is, from 0 to 1.
    pub grade: f64,
    /// How many rows before this one it was.
    pub back: usize,
    /// When it was.
    pub time: i64,
    /// The numbers at that time.
    pub values: Vec<f64>,
    /// What was to be expected instead.
    pub expected: Option<Vec<f64>>,
    /// How much each of the numbers has to do with it. They add up to 1.
    pub parts: Vec<f64>,
}

impl Detector {
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        let Settings { rows, fewest, .. } = settings;
        let ready_after = if rows > 1 {
            rows.max(fewest) + 1 - rows
        } else {
            fewest
        };
        Self::ready_after(settings, ready_after)
    }

    /// One that says something after `ready_after` rows.
    pub(crate) fn ready_after(settings: Settings, ready_after: usize) -> Self {
        let Settings {
            width,
            rows,
            decay,
            fill,
            ignored,
            seed,
            trees,
            sample,
            fewest,
            rate,
        } = settings;
        let ready_after = u64::try_from(ready_after).unwrap_or(u64::MAX);
        let forest = Forest::new(&Plan {
            size: width * rows,
            step: width,
            trees,
            sample,
            decay,
            first: count(fewest) / count(sample),
            ready_after,
            seed,
        });
        Self {
            stream: Stream::new(width, rows, decay, fill),
            forest,
            judge: Judge::new(width, decay, rate, ignored),
            width,
            decay,
        }
    }

    /// From now on, other differences are no anomaly.
    pub fn ignore(&mut self, ignored: Ignored) {
        self.judge.ignore(ignored);
    }

    /// How many rows were learnt.
    #[must_use]
    pub const fn seen(&self) -> u64 {
        self.forest.seen()
    }

    /// Takes less memory until the next row.
    pub fn rest(&mut self) {
        self.forest.rest();
    }

    /// Judges the `values` at `time`, which are `NaN` where one is missing, and learns them.
    pub fn next(&mut self, time: i64, values: &[f64]) -> Said {
        self.learn(time, values, true)
    }

    /// The same. What goes on for long is only usual then if it `adjusts`.
    pub(crate) fn learn(&mut self, time: i64, values: &[f64], adjusts: bool) -> Said {
        self.forest.wake();
        let row = Row { time, values };
        let mut said = Said {
            confidence: self.confidence(),
            seen: self.forest.seen(),
            ..Said::default()
        };
        let lost: i64 = self.stream.lost(time).as_();
        let number = self.stream.count() + lost;
        let Some(point) = self.stream.point(row) else {
            self.judge.skip(number);
            self.stream.update(row, None, &mut self.forest);
            return said;
        };
        let scaling = self.stream.scaling();
        let shifts = scaling.shifts();
        let asked = Asked {
            point: &point,
            row: number,
            width: self.width,
            scales: &scaling.scales(),
            shifts: &shifts,
            noise: &scaling.noise(),
            adjusts,
        };
        let Verdict {
            score,
            threshold,
            grade,
            cause,
        } = self.judge.judge(&asked, &self.forest);
        said.score = score;
        said.threshold = threshold;
        said.anomaly = cause.map(|cause| self.anomaly(row, &point, grade, &cause));
        self.stream.update(row, Some(&point), &mut self.forest);
        if said.anomaly.is_some() {
            let now = self.stream.scaling().shifts();
            self.judge.note(
                now.iter()
                    .zip(&shifts)
                    .map(|(now, before)| now - before)
                    .collect(),
            );
        }
        said
    }

    /// The next `rows`, or `None` as long as too little is known.
    pub(crate) fn foresee(&self, rows: usize) -> Option<Ranges> {
        if !self.forest.is_ready() {
            return None;
        }
        let scaling = self.stream.scaling();
        let (newest, next) = (self.stream.newest(), self.stream.count());
        let point = self.judge.without_anomaly(newest, &scaling.scales(), next);
        let mut ranges = self.forest.next(point, rows);
        scaling.place(&mut ranges);
        Some(ranges)
    }

    /// How much the numbers vary.
    pub(crate) fn spreads(&self) -> Vec<f64> {
        self.stream.scaling().spreads()
    }

    pub(crate) fn drifts(&self) -> Vec<Deviation> {
        self.stream.scaling().drifts()
    }

    pub(crate) fn set_drifts(&mut self, drifts: &[Deviation]) {
        self.stream.scaling_mut().set_drifts(drifts);
    }

    fn anomaly(&self, row: Row, point: &[f32], grade: f64, cause: &Cause) -> Anomaly {
        let start = point.len() - (cause.back + 1) * self.width;
        let places = start..start + self.width;
        let (time, values) = match cause.back {
            0 => (row.time, row.values),
            back => (self.stream.time(back - 1), self.stream.past(back - 1)),
        };
        let expected = cause.expected.as_ref().map(|expected| {
            let mut plain = self.stream.scaling().plain(&expected[places.clone()]);
            for (at, plain) in plain.iter_mut().enumerate() {
                if point[start + at].to_bits() == expected[start + at].to_bits() {
                    *plain = values[at];
                }
            }
            plain
        });
        let parts: Vec<f64> = places.map(|at| cause.blame.of(at)).collect();
        let sum: f64 = parts.iter().sum();
        Anomaly {
            grade,
            back: cause.back,
            time,
            values: values.to_vec(),
            expected,
            parts: parts.iter().map(|part| part / sum).collect(),
        }
    }

    fn confidence(&self) -> f64 {
        let seen = self.stream.rows();
        let known = |rows: u64| {
            let rows: f64 = rows.as_();
            rows * self.decay
        };
        let (all, quality) = (known(seen), self.stream.quality());
        if all == 0.0 {
            return 0.0;
        }
        if all >= 20.0 {
            return quality.min(1.0);
        }
        let first = known(seen.min(self.forest.ready_after()));
        (quality * (all.exp() - first.exp()) / (all.exp() - 1.0)).max(0.0)
    }
}
