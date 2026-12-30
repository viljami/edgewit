//! The score of a clause by how often it is in a text and how long that is.

use super::Stats;
use crate::similarity::{Held, Terms};

pub(super) struct Weigher {
    cache: [f32; 256],
    weight: f32,
    /// What scores the clause instead, with a formula other than BM25.
    terms: Option<Terms>,
}

impl Weigher {
    /// Weighs the terms that `held` counts among the texts of `stats`, whose idf together is `idf`.
    pub(super) fn of(stats: &Stats, held: &[Held], (boost, idf): (f32, f32)) -> Self {
        Self {
            cache: stats.norm_cache(),
            weight: stats.boost(boost) * idf,
            terms: Terms::of(stats, held, boost),
        }
    }

    /// The score of `freq` occurrences in a text whose length is kept as `length`.
    pub(super) fn score(&self, freq: f32, length: u8) -> f32 {
        match &self.terms {
            Some(terms) => terms.score(freq, length),
            None => self.weight - self.weight / (1.0 + freq * self.cache[usize::from(length)]),
        }
    }
}
