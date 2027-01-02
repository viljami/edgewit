//! Which of the points with a high score are anomalies: not those that an earlier anomaly explains, nor small ones, nor
//! those that go on as the ones before them.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{
    blame::Blame,
    deviation::Deviation,
    forest::Forest,
    judge::usual::Usual,
    numbers::{count, is_same, narrow},
    threshold::Threshold,
};

mod usual;

pub use usual::Ignored;

/// How much of the score of the last anomaly must be new for another one.
const NEW: f64 = 0.3;
/// So many streams may make one anomaly.
const MOST_CAUSES: usize = 5;
/// How many trees must know a point for it to be nothing new.
const KNOWN: f64 = 0.1;
/// How many anomalies there may be before they are the new normal.
const RUN: u32 = 2;

/// An earlier point.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Earlier {
    score: f64,
    threshold: f64,
    /// Which row of the stream it was.
    row: i64,
    /// What it would have been without its anomaly.
    expected: Option<Vec<f32>>,
    /// How far what is usual moved with it.
    moved: Option<Vec<f64>>,
}

/// A point and what is usual in its streams.
pub struct Asked<'a> {
    pub point: &'a [f32],
    pub row: i64,
    /// How many streams there are.
    pub width: usize,
    pub scales: &'a [f64],
    pub shifts: &'a [f64],
    pub noise: &'a [f64],
    /// Whether what goes on for long is usual then, and what some trees know already.
    pub adjusts: bool,
}

impl Asked<'_> {
    /// How many rows the point has.
    fn rows(&self) -> usize {
        self.point.len() / self.width
    }

    /// Where the newest row starts.
    fn newest(&self) -> usize {
        self.point.len() - self.width
    }
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub score: f64,
    pub threshold: f64,
    pub grade: f64,
    pub cause: Option<Cause>,
}

/// Where an anomaly is.
#[derive(Debug)]
pub struct Cause {
    /// How many rows before the newest.
    pub back: usize,
    pub blame: Blame,
    /// The point without the anomaly, when there is one that is likely enough.
    pub expected: Option<Vec<f32>>,
}

/// What a point looks like once nothing speaks against an anomaly.
struct Found {
    cause: Cause,
    /// The score without the anomaly.
    score: f64,
}

/// Why there is no anomaly.
struct Explained(Option<Vec<f32>>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Judge {
    threshold: Threshold,
    decay: f64,
    ignored: Ignored,
    last_score: f64,
    last: Option<Earlier>,
    last_anomaly: Earlier,
    /// How many anomalies there were in a row.
    run: u32,
    /// Of the values of that run, and of those that were expected.
    actual: Vec<Deviation>,
    expected: Vec<Deviation>,
}

impl Judge {
    /// `rate` is how often there may be an anomaly.
    pub fn new(width: usize, decay: f64, rate: f64, ignored: Ignored) -> Self {
        Self {
            threshold: Threshold::new(decay, rate),
            decay,
            ignored,
            last_score: 0.0,
            last: None,
            last_anomaly: Earlier::default(),
            run: 0,
            actual: vec![Deviation::new(decay); width],
            expected: vec![Deviation::new(decay); width],
        }
    }

    pub fn ignore(&mut self, ignored: Ignored) {
        self.ignored = ignored;
    }

    /// The point `row` cannot be judged yet.
    pub fn skip(&mut self, row: i64) {
        self.last = Some(Earlier {
            row,
            ..Earlier::default()
        });
    }

    /// What is usual moved by `moved` with the last point, which was an anomaly.
    pub fn note(&mut self, moved: Vec<f64>) {
        self.last_anomaly = self.last.clone().unwrap_or_default();
        self.last_anomaly.moved = Some(moved);
    }

    pub fn judge(&mut self, asked: &Asked, forest: &Forest) -> Verdict {
        let score = forest.score(asked.point);
        if score == 0.0 {
            self.skip(asked.row);
            return Verdict::default();
        }
        let is_series = asked.rows() > 1;
        let (threshold, mut grade) = self.threshold.grade(score, is_series, asked.adjusts);
        let is_candidate = grade > 0.0 && self.is_candidate(score, threshold, asked.rows());
        let before = match &self.last {
            Some(last) if last.expected.is_some() => last,
            _ => &self.last_anomaly,
        };
        let gap = usize::try_from(asked.row - before.row).unwrap_or_default();
        let is_usual = grade == 0.0;
        let mut without = score;
        let (mut cause, mut expected) = (None, None);
        if grade > 0.0 {
            let corrected = self.corrected(asked.point, asked.scales, before, gap);
            let usual = Usual {
                asked,
                ignored: &self.ignored,
            };
            let found = if usual.is_noise(&corrected) {
                Err(Explained(None))
            } else {
                find(
                    &usual,
                    forest,
                    &corrected,
                    (before, gap),
                    (score, threshold),
                )
            };
            match found {
                Ok(found) => {
                    without = found.score;
                    expected.clone_from(&found.cause.expected);
                    cause = Some(found.cause);
                }
                Err(Explained(point)) => {
                    grade = 0.0;
                    expected = point;
                }
            }
        }
        if is_candidate && asked.adjusts {
            self.follow(asked, expected.as_deref());
            let is_drift =
                self.run > RUN && grade > 0.0 && self.is_drift(asked, expected.as_deref());
            if is_drift || (self.run > 0 && gap < asked.rows()) {
                grade = 0.0;
            }
        }
        if grade > 0.0 {
            self.run += 1;
        } else {
            cause = None;
            if is_usual {
                self.end_run();
            } else if self.run > 0 {
                self.run += 1;
            }
        }
        self.last = Some(Earlier {
            score,
            threshold,
            row: asked.row,
            expected: cause.as_ref().and_then(|cause| cause.expected.clone()),
            moved: None,
        });
        self.threshold.update(score, without - self.last_score);
        if is_series {
            self.last_score = score;
        }
        if let Some(cause) = &mut cause {
            cause.blame.scale_to(score);
        }
        Verdict {
            score,
            threshold,
            grade,
            cause,
        }
    }

    /// Forgets the run of anomalies, now that a point is as usual.
    fn end_run(&mut self) {
        self.run = 0;
        for deviation in self.actual.iter_mut().chain(&mut self.expected) {
            deviation.reset();
        }
    }

    /// Whether `score` stands out from the one before too.
    fn is_candidate(&self, score: f64, threshold: f64, rows: usize) -> bool {
        self.last.as_ref().is_some_and(|last| {
            let run: f64 = self.run.as_();
            let more = 1.0 + (run / (2.0 * count(rows.max(10)))).max(0.2);
            score > last.score
                || last.score - last.threshold > score - threshold.max(last.threshold) * more
        })
    }

    /// The point as it would be had there been no anomaly `before`, `gap` rows ago.
    fn corrected(&self, point: &[f32], scales: &[f64], before: &Earlier, gap: usize) -> Vec<f32> {
        let mut point = point.to_vec();
        let width = scales.len();
        let rows = point.len() / width;
        if let Some(expected) = before.expected.as_ref().filter(|_| gap < rows) {
            let known = point.len() - gap * width;
            point[..known].copy_from_slice(&expected[gap * width..]);
        }
        let Some(moved) = before.moved.as_ref().filter(|_| gap < 2 * rows) else {
            return point;
        };
        let part = (-count(gap) * self.decay).exp();
        let first = point.len() - gap.min(rows) * width;
        for row in point[first..].chunks_mut(width) {
            for ((value, moved), scale) in row.iter_mut().zip(moved).zip(scales) {
                *value = narrow(f64::from(*value) + moved * part / scale);
            }
        }
        point
    }

    /// The newest `point`, before the row `next`, as it would be without the last anomaly.
    pub fn without_anomaly(&self, point: &[f32], scales: &[f64], next: i64) -> Vec<f32> {
        let before = &self.last_anomaly;
        let gap = usize::try_from(next - before.row).unwrap_or(usize::MAX);
        match &before.expected {
            Some(expected) if gap == 1 => expected.clone(),
            Some(_) if gap <= point.len() / scales.len() => {
                self.corrected(point, scales, before, gap)
            }
            _ => point.to_vec(),
        }
    }

    /// Learns the values of a run of anomalies.
    fn follow(&mut self, asked: &Asked, expected: Option<&[f32]>) {
        let newest = asked.newest();
        for (deviation, value) in self.actual.iter_mut().zip(&asked.point[newest..]) {
            deviation.update(f64::from(*value));
        }
        for (deviation, value) in self
            .expected
            .iter_mut()
            .zip(expected.iter().flat_map(|point| &point[newest..]))
        {
            deviation.update(f64::from(*value));
        }
    }

    /// Whether the newest values are as those of the run.
    fn is_drift(&self, asked: &Asked, expected: Option<&[f32]>) -> bool {
        let newest = asked.newest();
        (0..asked.width).all(|at| {
            let (actual, foreseen) = (&self.actual[at], &self.expected[at]);
            let gap = (actual.mean() - f64::from(asked.point[newest + at])).abs();
            let is_near = gap < (2.0 * actual.deviation()).max(asked.noise[at] / asked.scales[at]);
            is_near
                && expected.is_none_or(|expected| {
                    let gap = (foreseen.mean() - f64::from(expected[newest + at])).abs();
                    let most = foreseen.deviation().max(actual.deviation());
                    gap < 2.0 * most + 0.1 * (actual.mean() - foreseen.mean()).abs()
                })
        })
    }
}

/// Whether the point has an anomaly, `gap` rows after what was `before`. It is `corrected` for that.
fn find(
    usual: &Usual,
    forest: &Forest,
    corrected: &[f32],
    (before, gap): (&Earlier, usize),
    (score, threshold): (f64, f64),
) -> Result<Found, Explained> {
    let (point, width) = (usual.asked.point, usual.asked.width);
    let blame = forest.blame(corrected);
    let is_same = is_same(corrected, point);
    let back = most_blamed(&blame, width, gap.min(usual.asked.rows()));
    let start = usual.asked.newest() - back * width;
    let expected = expected(&blame, start, width, corrected, forest);
    // Only what came after the earlier anomaly can be a new one.
    let new = gap * width;
    let ideal = expected
        .as_ref()
        .filter(|_| new < point.len())
        .map(|expected| forest.blame(expected));
    let is_old = ideal.as_ref().is_some_and(|ideal| {
        let more = blame.distance(ideal, point.len() - new);
        more <= NEW * before.score || more * count(point.len()) / count(new) <= 1.2 * threshold
    });
    if is_old && !is_same && blame.sum() > threshold {
        return Err(Explained(None));
    }
    let gaps = usual.gaps(start);
    let is_within = |near: &[f32]| usual.is_within(&gaps, start, near);
    if usual.asked.adjusts && is_known(corrected, forest, is_within) {
        return Err(Explained(None));
    }
    let is_foreseen = expected
        .as_ref()
        .is_some_and(|expected| usual.is_within(&gaps, start, expected));
    if is_old || is_foreseen {
        return Err(Explained(expected));
    }
    let score = match (&expected, ideal) {
        (_, Some(ideal)) => ideal.sum(),
        (None, None) if !is_same => blame.sum(),
        _ => score,
    };
    let cause = Cause {
        back,
        blame,
        expected,
    };
    Ok(Found { cause, score })
}

/// How many rows before the newest the one is that adds most to the score, of the last `rows`.
fn most_blamed(blame: &Blame, width: usize, rows: usize) -> usize {
    let of_row = |back: usize| {
        let start = blame.len() - (back + 1) * width;
        (start..start + width).map(|at| blame.of(at)).sum::<f64>()
    };
    // Without a row to choose from, OpenSearch would look behind the point.
    let mut most = rows.saturating_sub(1);
    for back in (0..most).rev() {
        if of_row(back) > of_row(most) {
            most = back;
        }
    }
    most
}

/// `point` with the values of the row at `start` that are to blame as they usually are.
fn expected(
    blame: &Blame,
    start: usize,
    width: usize,
    point: &[f32],
    forest: &Forest,
) -> Option<Vec<f32>> {
    let mut causes = vec![start];
    if width > 1 {
        let mut parts: Vec<f64> = (start..start + width).map(|at| blame.of(at)).collect();
        let sum: f64 = parts.iter().sum();
        parts.sort_by(|a, b| b.total_cmp(a));
        if parts[0] < 0.1 * sum {
            return None;
        }
        let least = (0.1 * sum).min(0.1);
        let picked = 1 + parts[1..].iter().take_while(|part| **part >= least).count();
        if picked > MOST_CAUSES {
            return None;
        }
        let cutoff = parts[picked - 1];
        causes.clear();
        for at in start..start + width {
            let part = blame.of(at);
            if causes.len() < picked && part >= cutoff && (causes.is_empty() || part > sum * 0.1) {
                causes.push(at);
            }
        }
        // As in Java, where the list of the picked keeps a 0 for each that is not a cause after all.
        causes.resize(picked, 0);
    }
    (count(causes.len()) <= 0.5 * count(point.len())).then(|| forest.filled(point, &causes))
}

/// Whether enough trees have points near `point` that are `within` what is usual.
fn is_known(point: &[f32], forest: &Forest, within: impl Fn(&[f32]) -> bool) -> bool {
    let near = forest.near(point);
    let mean = near.iter().map(|near| near.distance).sum::<f64>() / count(near.len());
    let close = near
        .iter()
        .filter(|near| near.distance < 1.1 * mean && within(&near.point));
    let trees: f64 = close.map(|near| f64::from(near.trees)).sum();
    trees >= KNOWN * forest.size()
}
