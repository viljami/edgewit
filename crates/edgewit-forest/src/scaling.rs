//! Values of a stream as how far they are from what is usual there, so that those of several streams weigh the same.

use serde::{Deserialize, Serialize};

use crate::{
    caster::Ranges,
    deviation::Deviation,
    numbers::{count, narrow},
};

/// More times than this from what is usual counts the same.
const MOST: f64 = 100.0;

/// What is known of one of the streams.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Usual {
    value: Deviation,
    /// Of the difference to the value before.
    /// `None` once a value was not known.
    change: Option<Deviation>,
    /// Of the deviations of `value`.
    spread: Deviation,
    /// Of the deviations of `change`.
    noise: Deviation,
    /// Of the means of `change`. Detectors were kept without it.
    #[serde(skip)]
    drift: Deviation,
}

impl Usual {
    fn new(decay: f64, slow: f64) -> Self {
        Self {
            value: Deviation::new(decay),
            change: Some(Deviation::new(decay)),
            spread: Deviation::new(decay),
            noise: Deviation::new(slow),
            drift: Deviation::new(slow),
        }
    }

    fn update_value(&mut self, value: f64) {
        self.value.update(value);
        self.spread.update(self.value.deviation());
    }

    /// Learns the difference to the value before, `NaN` when one of them is not known.
    fn update_change(&mut self, change: f64) {
        // As in Java, whose sums are then `NaN` for good, and the deviations of that nothing.
        if change.is_nan() {
            self.change = None;
        }
        let deviation = self.change.as_mut().map_or(0.0, |known| {
            known.update(if known.count() == 0 { 0.0 } else { change });
            known.deviation()
        });
        self.noise.update(deviation);
        let mean = self.change.as_ref().map_or(0.0, Deviation::mean);
        self.drift.update(mean);
    }

    fn scale(&self) -> f64 {
        self.spread.mean().abs() + 1.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scaling {
    streams: Vec<Usual>,
}

impl Scaling {
    pub fn new(streams: usize, decay: f64) -> Self {
        Self {
            streams: vec![Usual::new(decay, 0.1 * decay); streams],
        }
    }

    /// What the first `rows` of the streams say of their values.
    pub fn of(rows: &[Vec<f64>], streams: usize, decay: f64) -> Self {
        let mut scaling = Self::new(streams, decay);
        for (stream, usual) in scaling.streams.iter_mut().enumerate() {
            for row in rows {
                usual.value.update(row[stream]);
            }
            for _ in rows {
                usual.spread.update(usual.value.deviation());
            }
        }
        scaling
    }

    /// Learns `values`, which came after `before`. Those that are `missing` were made up.
    pub fn update(&mut self, values: &[f64], before: &[f64], missing: &[usize]) {
        for (at, usual) in self.streams.iter_mut().enumerate() {
            if !missing.contains(&at) {
                usual.update_value(values[at]);
            }
            usual.update_change(values[at] - before[at]);
        }
    }

    pub fn scaled(&self, values: &[f64]) -> Vec<f32> {
        let scaled = self.streams.iter().zip(values).map(|(usual, value)| {
            let times = (value - usual.value.mean()) / usual.scale();
            narrow(times.clamp(-MOST, MOST))
        });
        scaled.collect()
    }

    /// The values that `scaled` stands for.
    pub fn plain(&self, scaled: &[f32]) -> Vec<f64> {
        let plain = self.streams.iter().zip(scaled).map(|(usual, times)| {
            let value = f64::from(*times) * usual.scale() + usual.value.mean();
            f64::from(narrow(value))
        });
        plain.collect()
    }

    /// The `ranges` of scaled values as those of plain ones.
    pub fn place(&self, ranges: &mut Ranges) {
        for (row, start) in (0..ranges.values.len())
            .step_by(self.streams.len())
            .enumerate()
        {
            for (at, usual) in self.streams.iter().enumerate() {
                let shift = usual.value.mean() + count(row) * usual.drift.mean();
                ranges.place(start + at, narrow(usual.scale()), narrow(shift));
            }
        }
    }

    /// How much one is in each stream.
    pub fn scales(&self) -> Vec<f64> {
        self.streams.iter().map(Usual::scale).collect()
    }

    /// Where nothing unusual is.
    pub fn shifts(&self) -> Vec<f64> {
        self.streams
            .iter()
            .map(|usual| usual.value.mean())
            .collect()
    }

    /// How much the values vary.
    pub fn spreads(&self) -> Vec<f64> {
        let spreads = self.streams.iter();
        spreads.map(|usual| usual.spread.mean().abs()).collect()
    }

    /// How much more a value is than the one before it, for the most part.
    pub fn drifts(&self) -> Vec<Deviation> {
        self.streams
            .iter()
            .map(|usual| usual.drift.clone())
            .collect()
    }

    pub fn set_drifts(&mut self, drifts: &[Deviation]) {
        for (usual, drift) in self.streams.iter_mut().zip(drifts) {
            usual.drift.clone_from(drift);
        }
    }

    /// How much the change from one value to the next varies.
    pub fn noise(&self) -> Vec<f64> {
        self.streams
            .iter()
            .map(|usual| usual.noise.mean().abs())
            .collect()
    }
}

/// The rows with what their missing values may be: `fill`, or something between those before and after them. OpenSearch
/// takes the nearer of the two for the farther, and so does this, for the same anomalies.
pub fn completed(rows: &[(i64, Vec<f64>)], streams: usize, fill: Option<&[f64]>) -> Vec<Vec<f64>> {
    let mut whole: Vec<Vec<f64>> = rows.iter().map(|(_, row)| row.clone()).collect();
    for stream in 0..streams {
        let there = |at: usize| !rows[at].1[stream].is_nan();
        if let Some(fill) = fill {
            for row in whole.iter_mut().filter(|row| row[stream].is_nan()) {
                row[stream] = fill[stream];
            }
            continue;
        }
        let Some(first) = (0..rows.len()).find(|at| there(*at)) else {
            for row in &mut whole {
                row[stream] = 0.0;
            }
            continue;
        };
        whole[0][stream] = rows[first].1[stream];
        let mut start = 0;
        while start + 1 < rows.len() {
            let end = (start + 1..rows.len()).find(|at| there(*at));
            let last = end.unwrap_or(rows.len());
            for at in start + 1..last {
                whole[at][stream] = match end {
                    None => whole[start][stream],
                    Some(end) => {
                        let time = |at: usize| count_of(rows[at].0 - rows[start].0);
                        let part = time(at) / time(end);
                        part * whole[start][stream] + (1.0 - part) * whole[end][stream]
                    }
                };
            }
            start = last;
        }
    }
    whole
}

fn count_of(time: i64) -> f64 {
    count(usize::try_from(time).unwrap_or_default())
}
