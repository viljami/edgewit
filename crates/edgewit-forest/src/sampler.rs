//! The points that one tree keeps of a stream: each is as likely to stay as any other of its age.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{numbers::count, random::replayed};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sampler {
    size: usize,
    /// How much less a point counts with each one after it.
    decay: f64,
    /// The share of `size` that is filled with the first points there are.
    first: f64,
    seed: i64,
    /// Weights and points. The first is the heaviest, the next to go, and none is heavier than the one at half its place.
    heap: Vec<(f32, u16)>,
}

/// What becomes of a point.
pub enum Said {
    Ignored,
    /// It stays with this weight, in place of the point given.
    Taken(f32, Option<u16>),
}

impl Sampler {
    pub const fn new(size: usize, decay: f64, first: f64, seed: i64) -> Self {
        Self {
            size,
            decay,
            first,
            seed,
            heap: Vec::new(),
        }
    }

    /// Whether the point number `at` of the stream stays.
    pub fn offer(&mut self, at: u64) -> Said {
        let mut random = 0.0;
        while random == 0.0 {
            random = replayed(&mut self.seed);
        }
        let age: f64 = at.as_();
        let weight: f32 = (-age * self.decay + (-random.ln()).ln()).as_();
        if self.heap.len() < self.size && replayed(&mut self.seed) < self.room() {
            return Said::Taken(weight, None);
        }
        match self.heap.first() {
            Some((heaviest, _)) if weight < *heaviest => Said::Taken(weight, Some(self.pop())),
            _ => Said::Ignored,
        }
    }

    /// How likely a point stays because there is room for it.
    fn room(&self) -> f64 {
        let filled = count(self.heap.len());
        if filled < self.first * count(self.size) {
            return 1.0;
        }
        if self.first >= 1.0 {
            return 0.0;
        }
        1.0 - (filled / count(self.size) - self.first) / (1.0 - self.first)
    }

    fn pop(&mut self) -> u16 {
        let (_, point) = self.heap.swap_remove(0);
        let mut at = 0;
        loop {
            let child = 2 * at + 1;
            let weight = |at: usize| self.heap.get(at).map(|(weight, _)| *weight);
            let Some(mut heavier) = weight(child) else {
                break;
            };
            let mut next = child;
            if let Some(other) = weight(child + 1).filter(|other| *other > heavier) {
                (heavier, next) = (other, child + 1);
            }
            if heavier <= self.heap[at].0 {
                break;
            }
            self.heap.swap(at, next);
            at = next;
        }
        point
    }

    /// Keeps `point` with the weight that [`Sampler::offer`] said.
    pub fn push(&mut self, weight: f32, point: u16) {
        let mut at = self.heap.len();
        self.heap.push((weight, point));
        while at > 0 && self.heap[(at - 1) / 2].0 < weight {
            self.heap.swap(at, (at - 1) / 2);
            at = (at - 1) / 2;
        }
    }
}
