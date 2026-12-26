//! The points that the trees of a forest share. Two that follow each other in a stream have all but the newest values in
//! common, which are kept once.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::numbers::is_same;

/// Where a point is, with no trees that use it.
const FREE: usize = usize::MAX;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Points {
    /// The length of a point.
    size: usize,
    /// How many values of a point are new.
    step: usize,
    values: Vec<f32>,
    /// Where each point starts in `values`, and how many trees use it.
    places: Vec<(usize, u32)>,
    free: Vec<u16>,
    /// How many values there may be before those of no point go.
    limit: usize,
}

impl Points {
    /// For points of `size` values, of which `step` are new. `count` is how many to expect at first.
    pub fn new(size: usize, step: usize, count: usize) -> Self {
        Self {
            size,
            step,
            values: Vec::new(),
            places: Vec::new(),
            free: Vec::new(),
            limit: count * size,
        }
    }

    /// Adds `point`, which one user holds then.
    pub fn add(&mut self, point: &[f32]) -> u16 {
        if self.values.len() + self.size > self.limit {
            self.compact();
            self.limit = self
                .limit
                .max(self.values.len() + self.values.len() / 4 + self.size);
        }
        let common = self.size - self.step;
        let end = self.values.len();
        let follows = end >= common && is_same(&self.values[end - common..], &point[..common]);
        let new = if follows { &point[common..] } else { point };
        self.values.extend_from_slice(new);
        let place = (self.values.len() - self.size, 1);
        if let Some(index) = self.free.pop() {
            self.places[usize::from(index)] = place;
            return index;
        }
        self.places.push(place);
        (self.places.len() - 1).as_()
    }

    pub fn get(&self, index: u16) -> &[f32] {
        let (start, _) = self.places[usize::from(index)];
        &self.values[start..start + self.size]
    }

    pub fn hold(&mut self, index: u16) {
        self.places[usize::from(index)].1 += 1;
    }

    pub fn release(&mut self, index: u16) {
        let place = &mut self.places[usize::from(index)];
        place.1 -= 1;
        if place.1 == 0 {
            *place = (FREE, 0);
            self.free.push(index);
        }
    }

    /// Drops the values that are of no point.
    fn compact(&mut self) {
        let mut used: Vec<&mut (usize, u32)> = self.places.iter_mut().collect();
        used.retain(|(start, _)| *start != FREE);
        used.sort_unstable_by_key(|(start, _)| *start);
        // What is before `kept` is in its new place, and what was before `read` was looked at.
        let (mut kept, mut read) = (0, 0);
        for (start, _) in used {
            let end = *start + self.size;
            let from = read.max(*start);
            self.values.copy_within(from..end, kept);
            kept += end - from;
            read = end;
            *start = kept - self.size;
        }
        self.values.truncate(kept);
    }
}
