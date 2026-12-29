//! A group of points while a summary is made.

use num_traits::AsPrimitive;

use super::Distance;

/// How much farther than the nearest group another may be, for a point to be in it too.
const SHARED: f64 = 1.25;

pub struct Point {
    pub place: Vec<f32>,
    /// How many rows it counts for.
    pub weight: f32,
}

#[derive(Clone)]
pub struct Group {
    pub middle: Vec<f32>,
    pub weight: f64,
    /// How far its points are from the middle, added up.
    ways: f64,
    /// Its points, and how much of each is in it.
    points: Vec<(usize, f32)>,
}

impl Group {
    pub fn new(point: &Point) -> Self {
        Self {
            middle: point.place.clone(),
            weight: point.weight.into(),
            ways: 0.0,
            points: Vec::new(),
        }
    }

    /// How far its points are from the middle.
    pub fn radius(&self) -> f64 {
        if self.weight > 0.0 {
            self.ways / self.weight
        } else {
            0.0
        }
    }

    fn add(&mut self, at: usize, weight: f32) {
        self.points.push((at, weight));
        self.weight += f64::from(weight);
    }

    /// Moves the middle to the median of its points, for each number on its own.
    fn settle(&mut self, all: &[Point], distance: Distance) {
        self.ways = 0.0;
        for (axis, middle) in self.middle.iter_mut().enumerate() {
            let value = |at: usize| all[at].place[axis];
            self.points
                .sort_by(|(a, _), (b, _)| value(*a).total_cmp(&value(*b)));
            let mut left = self.weight / 2.0;
            let median = self.points.iter().find(|(_, weight)| {
                let weight = f64::from(*weight);
                let is_it = left <= weight;
                left -= weight;
                is_it
            });
            if let Some((at, _)) = median.or(self.points.last()) {
                *middle = value(*at);
            }
        }
        for (at, weight) in &self.points {
            self.ways += distance.between(&self.middle, &all[*at].place) * f64::from(*weight);
        }
    }

    /// Takes `other` in, which moves the middle a little.
    pub fn absorb(&mut self, other: &Self, distance: Distance) {
        let way = distance.between(&other.middle, &self.middle);
        let ratio = (2.0 * (self.weight - other.weight) / (self.weight + other.weight)).exp();
        let part = ratio / (1.0 + ratio);
        for (own, others) in self.middle.iter_mut().zip(&other.middle) {
            let moved = part * f64::from(*own) + (1.0 - part) * f64::from(*others);
            *own = moved.as_();
        }
        self.ways += (self.weight * (1.0 - part) + other.weight * part) * way;
        self.weight += other.weight;
    }
}

/// Puts each of `points` in the nearest group, or in parts in those that are about as near, and moves the groups to the
/// middle of their points.
pub fn assign(points: &[Point], groups: &mut [Group], distance: Distance) {
    for group in &mut *groups {
        group.points.clear();
        group.weight = 0.0;
    }
    for (at, point) in points.iter().enumerate() {
        let ways = groups.iter();
        let ways: Vec<f64> = ways
            .map(|group| distance.between(&point.place, &group.middle))
            .collect();
        let nearest = ways.iter().copied().fold(f64::MAX, f64::min);
        if nearest == 0.0 {
            let mut there = ways
                .iter()
                .zip(&mut *groups)
                .filter(|(way, _)| **way == 0.0);
            if let Some((_, group)) = there.next() {
                group.add(at, point.weight);
            }
            continue;
        }
        let near = |way: &f64| *way <= SHARED * nearest;
        let sum: f64 = ways
            .iter()
            .filter(|way| near(way))
            .map(|way| nearest / way)
            .sum();
        for (way, group) in ways.iter().zip(&mut *groups) {
            if near(way) {
                let part = f64::from(point.weight) * nearest / (way * sum);
                group.add(at, part.as_());
            }
        }
    }
    for group in groups {
        group.settle(points, distance);
    }
}
