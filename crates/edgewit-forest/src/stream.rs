//! The values of a stream on their way to the forest: scaled, and with others in place of those that are missing.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{
    deviation::Deviation,
    forest::Forest,
    numbers::{count, shift_in},
    scaling::{Scaling, completed},
};

/// How many rows it takes to know what is usual.
const START: usize = 10;

/// What stands in for a value that is missing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Fill {
    /// The one before it.
    #[default]
    Previous,
    Values(Vec<f64>),
    /// Nothing: no value is missing, and it does not matter how much time is between two rows.
    Nothing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stream {
    fill: Fill,
    decay: f64,
    /// The first rows, with `None` where one is missing, until there are enough.
    first: Vec<(i64, Vec<Option<f64>>)>,
    /// How many rows there were.
    rows: u64,
    scaling: Scaling,
    /// Of the time from one row to the next.
    gaps: Deviation,
    /// How much of the rows was there.
    quality: Deviation,
    recent: Recent,
}

/// The rows of one point, the newest last.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Recent {
    times: Vec<i64>,
    values: Vec<f64>,
    scaled: Vec<f32>,
    /// How many of them were made up.
    made_up: i64,
    /// How many rows there were, with those that were made up.
    count: i64,
}

impl Recent {
    /// Goes on by one row.
    fn push(&mut self, time: i64, values: &[f64], scaled: &[f32]) {
        shift_in(&mut self.values, values);
        shift_in(&mut self.scaled, scaled);
        if self.times.len() > 1 && self.times[0] == self.times[1] {
            self.made_up -= 1;
        }
        shift_in(&mut self.times, &[time]);
        self.count += 1;
    }
}

/// A row of a stream.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub time: i64,
    /// `NaN` where one is missing.
    pub values: &'a [f64],
}

impl Row<'_> {
    pub fn missing(&self) -> Vec<usize> {
        let places = self.values.iter().enumerate();
        let missing = places.filter(|(_, value)| value.is_nan());
        missing.map(|(at, _)| at).collect()
    }
}

impl Stream {
    /// A stream of `width` values at a time, of which `rows` make a point.
    pub fn new(width: usize, rows: usize, decay: f64, fill: Fill) -> Self {
        Self {
            fill,
            decay,
            first: Vec::new(),
            rows: 0,
            scaling: Scaling::new(width, decay),
            gaps: Deviation::new(decay),
            quality: Deviation::new(decay),
            recent: Recent {
                times: vec![0; rows],
                values: vec![0.0; rows * width],
                scaled: vec![0.0; rows * width],
                made_up: 0,
                count: 0,
            },
        }
    }

    pub const fn rows(&self) -> u64 {
        self.rows
    }

    pub const fn count(&self) -> i64 {
        self.recent.count
    }

    pub const fn scaling(&self) -> &Scaling {
        &self.scaling
    }

    pub const fn scaling_mut(&mut self) -> &mut Scaling {
        &mut self.scaling
    }

    /// The point of the newest rows.
    pub fn newest(&self) -> &[f32] {
        &self.recent.scaled
    }

    pub fn quality(&self) -> f64 {
        self.quality.mean()
    }

    fn width(&self) -> usize {
        self.recent.values.len() / self.recent.times.len()
    }

    /// Whether rows are made up where there is more time between two than usual.
    fn fills_gaps(&self) -> bool {
        self.recent.times.len() > 1 && self.fill != Fill::Nothing
    }

    /// The values `back` rows ago, 0 for the newest.
    pub fn past(&self, back: usize) -> &[f64] {
        let end = self.recent.values.len() - back * self.width();
        &self.recent.values[end - self.width()..end]
    }

    /// When the row `back` rows ago was.
    pub fn time(&self, back: usize) -> i64 {
        self.recent.times[self.recent.times.len() - 1 - back]
    }

    pub fn last_time(&self) -> i64 {
        self.recent.times.last().copied().unwrap_or_default()
    }

    /// How many rows are missing before one at `time`.
    pub fn lost(&self, time: i64) -> usize {
        if self.fills_gaps() {
            lost(time - self.last_time(), self.gaps.step(), self.recent.count)
        } else {
            0
        }
    }

    /// The point that the stream has with `row`, or `None` as long as too little is known.
    pub fn point(&self, row: Row) -> Option<Vec<f32>> {
        if !self.first.is_empty() || self.rows == 0 {
            return None;
        }
        let mut scaled = self.recent.scaled.clone();
        let between = self.scaling.scaled(self.fill());
        // Older rows are not in the point any more.
        for _ in 0..self.lost(row.time).min(self.recent.times.len()) {
            shift_in(&mut scaled, &between);
        }
        shift_in(&mut scaled, &self.scaling.scaled(&self.whole(row)));
        Some(scaled)
    }

    /// What stands in for missing values now.
    fn fill(&self) -> &[f64] {
        match &self.fill {
            Fill::Previous | Fill::Nothing => self.past(0),
            Fill::Values(values) => values,
        }
    }

    /// The values of `row`, with others in place of those that are missing.
    fn whole(&self, row: Row) -> Vec<f64> {
        let values = row.values.iter().zip(self.fill());
        let values = values.map(|(value, before)| if value.is_nan() { *before } else { *value });
        values.collect()
    }

    /// Goes on with `row`, whose `point` was [`Stream::point`].
    pub fn update(&mut self, row: Row, point: Option<&[f32]>, forest: &mut Forest) {
        let missing = row.missing();
        let Some(point) = point else {
            let values = row
                .values
                .iter()
                .map(|value| (!value.is_nan()).then_some(*value));
            self.first.push((row.time, values.collect()));
            if self.first.len() == START {
                self.start(forest);
            }
            return;
        };
        let last = self.last_time();
        let before = self.past(0).to_vec();
        let values = self.whole(row);
        if self.fills_gaps() {
            let between = self.fill().to_vec();
            for _ in 0..self.lost(row.time) {
                self.go_on(row.time, &between, true, forest);
            }
            self.go_on(row.time, &values, missing.len() == values.len(), forest);
        } else {
            let scaled = &point[point.len() - values.len()..];
            self.recent.push(row.time, &values, scaled);
            self.quality
                .update(1.0 - count(missing.len()) / count(values.len()));
            forest.update(scaled, false);
        }
        self.gaps.update_whole(row.time - last);
        let known = if self.fills_gaps() {
            &values
        } else {
            row.values
        };
        self.scaling.update(known, &before, &missing);
        if missing.len() < values.len() || !self.fills_gaps() {
            self.rows += 1;
        }
    }

    fn go_on(&mut self, time: i64, values: &[f64], is_made_up: bool, forest: &mut Forest) {
        self.push(time, values, None);
        let recent = &mut self.recent;
        let rows: i64 = recent.times.len().as_();
        if is_made_up {
            recent.made_up = (recent.made_up + 1).min(rows);
        } else if recent.made_up > 0 {
            recent.made_up -= 1;
        }
        self.learn(forest);
    }

    fn push(&mut self, time: i64, values: &[f64], scaling: Option<&Scaling>) {
        let scaled = scaling.unwrap_or(&self.scaling).scaled(values);
        self.recent.push(time, values, &scaled);
    }

    /// Gives the forest the newest point, which it learns when enough of it is real.
    fn learn(&mut self, forest: &mut Forest) {
        let rows = self.recent.times.len();
        let made_up: f64 = self.recent.made_up.as_();
        let made_up = (made_up / count(rows)).min(1.0);
        self.quality.update(1.0 - made_up);
        let is_whole = usize::try_from(self.recent.count).is_ok_and(|count| count >= rows);
        let newest = &self.recent.scaled[self.recent.scaled.len() - self.width()..];
        forest.update(newest, made_up >= 0.5 || !is_whole);
    }

    /// Takes in the first rows, now that they say what is usual.
    fn start(&mut self, forest: &mut Forest) {
        let first = std::mem::take(&mut self.first);
        let width = self.width();
        let lost_values: usize = first
            .iter()
            .map(|(_, row)| row.iter().filter(|value| value.is_none()).count())
            .sum();
        let rows: Vec<(i64, Vec<f64>)> = first
            .into_iter()
            .map(|(time, row)| {
                (
                    time,
                    row.into_iter()
                        .map(|value| value.unwrap_or(f64::NAN))
                        .collect(),
                )
            })
            .collect();
        let fill = match &self.fill {
            Fill::Previous | Fill::Nothing => None,
            Fill::Values(values) => Some(values.as_slice()),
        };
        let whole = completed(&rows, width, fill);
        let scaling = Scaling::of(&whole, width, self.decay);
        let mut gaps = Deviation::new(0.0);
        for pair in rows.windows(2) {
            gaps.update_whole(pair[1].0 - pair[0].0);
        }
        self.recent.times.fill(rows[0].0);
        self.recent.made_up = if self.fills_gaps() {
            self.recent.times.len().as_()
        } else {
            0
        };
        for ((time, _), row) in rows.iter().zip(&whole) {
            let (end, before) = (self.last_time(), self.past(0).to_vec());
            if self.fills_gaps() && self.recent.count > 0 {
                let lost = lost(time - end, gaps.step(), self.recent.count);
                let steps: f64 = count(lost) + 1.0;
                for at in 1..=lost {
                    let part = count(at) * (1.0 / steps);
                    let between = before.iter().zip(row);
                    let between: Vec<f64> = between.map(|(a, b)| a + part * (b - a)).collect();
                    self.push(*time, &between, Some(&scaling));
                    self.recent.made_up += 1;
                    self.learn(forest);
                }
            }
            let before = self.past(0).to_vec();
            self.push(*time, row, Some(&scaling));
            self.gaps.update_whole(time - end);
            self.scaling.update(row, &before, &[]);
            if self.fills_gaps() {
                self.learn(forest);
            } else {
                self.quality
                    .update(1.0 - count(lost_values) / count(rows.len()));
                let newest = &self.recent.scaled[self.recent.scaled.len() - width..];
                forest.update(newest, false);
            }
        }
        self.rows = START as u64;
    }
}

/// How many rows are missing in a `gap` when one comes every `step`, after `count` rows.
fn lost(gap: i64, step: f64, count: i64) -> usize {
    let gap: f64 = gap.as_();
    let steps = gap / step;
    if count <= 1 || steps < 1.5 {
        return 0;
    }
    let steps: usize = steps.ceil().as_();
    steps - 1
}
