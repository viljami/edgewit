//! What the matching documents of one id make together, as Lucene's `GlobalOrdinalsWithScoreCollector` adds them up.

use num_traits::AsPrimitive;
use tantivy::Score;

use crate::search::nested::ScoreMode;

/// How many there are, and their scores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tally {
    pub count: u32,
    sum: Score,
    min: Score,
    max: Score,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            count: 0,
            sum: 0.0,
            min: Score::INFINITY,
            max: Score::NEG_INFINITY,
        }
    }
}

impl Tally {
    pub fn add(&mut self, score: Score) {
        self.count += 1;
        self.sum += score;
        self.min = self.min.min(score);
        self.max = self.max.max(score);
    }

    /// One score of at least one document's.
    #[must_use]
    pub fn score(&self, mode: ScoreMode) -> Score {
        match mode {
            ScoreMode::None => 1.0,
            ScoreMode::Sum => self.sum,
            ScoreMode::Min => self.min,
            ScoreMode::Max => self.max,
            ScoreMode::Avg => {
                let count: Score = self.count.as_();
                self.sum / count
            }
        }
    }
}

#[cfg(test)]
mod tests;
