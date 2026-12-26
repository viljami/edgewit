//! What the matching documents of each id make together, as Lucene's `GlobalOrdinalsWithScoreCollector` adds them up.

use std::ops::RangeInclusive;

use num_traits::AsPrimitive;
use tantivy::Score;

use crate::{breaker, search::nested::ScoreMode};

/// How many documents each id has, by its number, and their score.
#[derive(Debug)]
pub struct Tallies {
    mode: ScoreMode,
    counts: Vec<u32>,
    /// None for [`ScoreMode::None`]. The sum of all scores for an average.
    scores: Vec<Score>,
}

impl Tallies {
    #[must_use]
    pub const fn new(mode: ScoreMode) -> Self {
        Self {
            mode,
            counts: Vec::new(),
            scores: Vec::new(),
        }
    }

    /// Makes room for `ids` ids.
    pub fn grow(&mut self, ids: usize) {
        let more = ids.saturating_sub(self.counts.len());
        breaker::grew(more * size_of::<u32>());
        self.counts.resize(ids, 0);
        if self.mode != ScoreMode::None {
            breaker::grew(more * size_of::<Score>());
            self.scores.resize(ids, 0.0);
        }
    }

    /// Adds a document of the id `number`, with its score unless there are no scores.
    pub fn add(&mut self, number: u32, score: Option<Score>) {
        let Some(count) = self.counts.get_mut(number as usize) else {
            return;
        };
        *count += 1;
        if let Some(score) = score
            && let Some(made) = self.scores.get_mut(number as usize)
        {
            *made = match self.mode {
                ScoreMode::Min if *count > 1 => made.min(score),
                ScoreMode::Max if *count > 1 => made.max(score),
                ScoreMode::Min | ScoreMode::Max => score,
                ScoreMode::None | ScoreMode::Sum | ScoreMode::Avg => *made + score,
            };
        }
    }

    /// The score that the documents of the id `number` make; `None` when their number is not one of `counts`.
    #[must_use]
    pub fn score(&self, number: u32, counts: &RangeInclusive<u32>) -> Option<Score> {
        let count = self.counts.get(number as usize)?;
        if !counts.contains(count) {
            return None;
        }
        let Some(made) = self.scores.get(number as usize) else {
            return Some(1.0);
        };
        if self.mode == ScoreMode::Avg {
            let count: Score = count.as_();
            return Some(made / count);
        }
        Some(*made)
    }
}

#[cfg(test)]
mod tests;
