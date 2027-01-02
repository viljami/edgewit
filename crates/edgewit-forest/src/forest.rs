//! A forest of random cut trees over a stream, whose trees each keep a sample of the points of their own.

use serde::{Deserialize, Serialize};

use crate::{
    blame::Blame,
    caster::Ranges,
    numbers::{count, is_same, shift_in},
    points::Points,
    random::Random,
    sampler::{Said, Sampler},
    tree::Tree,
    visit,
};

/// The part of the trees whose values a range ends with.
const MOST: f64 = 0.9;

/// How a forest grows.
#[derive(Debug, Clone)]
pub struct Plan {
    /// How many values a point has.
    pub size: usize,
    /// How many of them the stream has at a time.
    pub step: usize,
    pub trees: usize,
    /// How many points each tree keeps. Together, they may keep 65,535.
    pub sample: usize,
    /// How much less a point counts with each one after it.
    pub decay: f64,
    /// The share of `sample` that is filled with the first points there are.
    pub first: f64,
    /// How many times the stream has values before the forest says something.
    pub ready_after: u64,
    /// Where the trees start from: with the same seed, the same points have the same scores.
    pub seed: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Forest {
    points: Points,
    trees: Vec<(Sampler, Tree)>,
    /// The last values of the stream, which the next point starts with.
    recent: Vec<f32>,
    /// How many values the stream has at a time.
    step: usize,
    /// How many times the stream had values.
    seen: u64,
    /// How many of them it takes before the forest says something.
    ready_after: u64,
}

/// A point that some trees have near another one.
pub struct Near {
    pub point: Vec<f32>,
    pub distance: f64,
    pub trees: u32,
}

impl Forest {
    #[must_use]
    pub fn new(plan: &Plan) -> Self {
        let Plan { size, step, .. } = *plan;
        let mut random = Random::new(plan.seed);
        let trees = (0..plan.trees).map(|_| {
            let tree = Tree::new(random.long());
            let sampler = Sampler::new(plan.sample, plan.decay, plan.first, random.long());
            (sampler, tree)
        });
        Self {
            trees: trees.collect(),
            points: Points::new(size, step, 2 * plan.sample),
            recent: vec![0.0; size],
            step,
            seen: 0,
            ready_after: plan.ready_after,
        }
    }

    #[must_use]
    pub const fn seen(&self) -> u64 {
        self.seen
    }

    #[must_use]
    pub const fn ready_after(&self) -> u64 {
        self.ready_after
    }

    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.seen >= self.ready_after && self.trees.iter().all(|(_, tree)| tree.size() > 0)
    }

    /// Goes on with the next `values` of the stream. The trees do not learn the point if it is `silent`.
    pub fn update(&mut self, values: &[f32], silent: bool) {
        shift_in(&mut self.recent, values);
        self.seen += 1;
        let steps = self.recent.len() / self.step;
        let before = u64::try_from(steps).unwrap_or(u64::MAX);
        if silent || self.seen < before {
            return;
        }
        self.wake();
        let new = self.points.add(&self.recent);
        for (sampler, tree) in &mut self.trees {
            let Said::Taken(weight, old) = sampler.offer(self.seen - before) else {
                continue;
            };
            if let Some(old) = old {
                tree.remove(old, &self.points);
                self.points.release(old);
            }
            let kept = tree.add(new, &self.points);
            self.points.hold(kept);
            sampler.push(weight, kept);
        }
        self.points.release(new);
    }

    /// Finds again what [`Forest::rest`] let go. Needed before anything else is asked.
    pub fn wake(&mut self) {
        for (_, tree) in &mut self.trees {
            tree.wake(&self.points);
        }
    }

    /// Takes less memory until the next use.
    pub fn rest(&mut self) {
        for (_, tree) in &mut self.trees {
            tree.rest();
        }
    }

    /// How many trees there are.
    #[must_use]
    pub fn size(&self) -> f64 {
        count(self.trees.len())
    }

    fn trees(&self) -> impl Iterator<Item = &Tree> {
        self.trees.iter().map(|(_, tree)| tree)
    }

    /// How unusual `point` is: about 1 for a usual one, and more for others.
    #[must_use]
    pub fn score(&self, point: &[f32]) -> f64 {
        if !self.is_ready() {
            return 0.0;
        }
        let scores = self
            .trees()
            .map(|tree| visit::score::score(tree, &self.points, point));
        scores.sum::<f64>() / self.size()
    }

    /// What makes `point` unusual.
    #[must_use]
    pub fn blame(&self, point: &[f32]) -> Blame {
        let mut blame = Blame::none(point.len());
        if self.is_ready() {
            for tree in self.trees() {
                blame.add(&visit::blame::blame(tree, &self.points, point));
            }
            blame.scale(1.0 / self.size());
        }
        blame
    }

    /// `point` with the values at the places `missing` as they usually are when the others are as they are.
    pub fn filled(&self, point: &[f32], missing: &[usize]) -> Vec<f32> {
        if !self.is_ready() {
            return vec![0.0; point.len()];
        }
        let is_missing: Vec<bool> = (0..point.len()).map(|at| missing.contains(&at)).collect();
        let found = self
            .trees()
            .filter_map(|tree| visit::fill::filled(tree, &self.points, point, &is_missing));
        let found: Vec<Vec<f32>> = found.collect();
        let mut filled = point.to_vec();
        for at in missing {
            let mut values: Vec<f32> = found.iter().map(|point| point[*at]).collect();
            values.sort_by(f32::total_cmp);
            filled[*at] = values[(values.len() - 1) / 2];
        }
        filled
    }

    /// What is likely to follow `point` in the next `rows`, and what most trees have it between.
    pub(crate) fn next(&self, mut point: Vec<f32>, rows: usize) -> Ranges {
        let newest = point.len() - self.step;
        let is_missing: Vec<bool> = (0..point.len()).map(|at| at >= newest).collect();
        let mut ranges = Ranges::default();
        for _ in 0..rows {
            point.copy_within(self.step.., 0);
            let found = self
                .trees()
                .filter_map(|tree| visit::fill::filled(tree, &self.points, &point, &is_missing));
            let found: Vec<Vec<f32>> = found.collect();
            for (at, number) in point.iter_mut().enumerate().skip(newest) {
                let mut values: Vec<f32> = found.iter().map(|point| point[at]).collect();
                values.sort_by(f32::total_cmp);
                let all = count(values.len());
                let value = pick(&values, all / 2.0);
                ranges.lower.push(pick(&values, all * (1.0 - MOST)));
                ranges.upper.push(pick(&values, all * MOST));
                ranges.values.push(value);
                *number = value;
            }
        }
        ranges
    }

    /// The points that the trees have where `point` would be.
    #[must_use]
    pub fn near(&self, point: &[f32]) -> Vec<Near> {
        let mut all: Vec<Near> = Vec::new();
        for tree in self.trees() {
            let Some(root) = tree.root() else {
                continue;
            };
            let (_, leaf) = tree.way(root, point);
            let there = self.points.get(leaf);
            if let Some(near) = all.iter_mut().find(|near| is_same(&near.point, there)) {
                near.trees += 1;
                continue;
            }
            let gaps = point.iter().zip(there).map(|(a, b)| f64::from(a - b));
            all.push(Near {
                point: there.to_vec(),
                distance: gaps.map(|gap| gap * gap).sum::<f64>().sqrt(),
                trees: 1,
            });
        }
        all
    }
}

/// The value of sorted `values` with so many up to it.
fn pick(values: &[f32], up_to: f64) -> f32 {
    let found = values.iter().zip(1_u32..);
    let mut found = found.filter(|(_, number)| f64::from(*number) >= up_to);
    let found = found.next().map(|(value, _)| value);
    found.or(values.last()).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests;
