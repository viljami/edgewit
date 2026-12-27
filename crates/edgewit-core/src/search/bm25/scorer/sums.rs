//! The scores of the documents of a stretch, added up one clause at a time: reading a clause's documents in a row costs
//! less than asking every clause for its next document at each one.

use tantivy::DocId;

/// Documents per word of [`Sums::found`].
const BITS: DocId = u64::BITS;

/// The documents found from `base` on, and the sums of their scores.
pub struct Sums {
    base: DocId,
    /// The first document past the stretch.
    end: DocId,
    /// A bit per document that a clause has.
    found: Vec<u64>,
    scores: Vec<f64>,
}

impl Sums {
    /// The most documents of a stretch.
    pub const LONGEST: DocId = 4096;

    pub const fn new() -> Self {
        Self {
            base: 0,
            end: 0,
            found: Vec::new(),
            scores: Vec::new(),
        }
    }

    /// Forgets what it held for the documents `base..end`, at most [`Self::LONGEST`].
    pub fn start(&mut self, base: DocId, end: DocId) {
        (self.base, self.end) = (base, end);
        self.found.clear();
        self.scores.clear();
        self.found.resize(place((end - base).div_ceil(BITS)), 0);
        self.scores.resize(place(end - base), 0.0);
    }

    /// The first document past the stretch.
    pub const fn end(&self) -> DocId {
        self.end
    }

    /// Adds `score` to that of `doc`, one of the stretch.
    pub fn add(&mut self, doc: DocId, score: f32) {
        let at = doc - self.base;
        self.found[place(at / BITS)] |= 1 << (at % BITS);
        self.scores[place(at)] += f64::from(score);
    }

    /// The first document found at or after `from`, and the sum of its scores.
    pub fn next(&self, from: DocId) -> Option<(DocId, f64)> {
        let from = from.max(self.base) - self.base;
        let mut word = from / BITS;
        let mut bits = self.found.get(place(word))? & (u64::MAX << (from % BITS));
        while bits == 0 {
            word += 1;
            bits = *self.found.get(place(word))?;
        }
        let at = word * BITS + bits.trailing_zeros();
        Some((self.base + at, self.scores[place(at)]))
    }
}

fn place(at: DocId) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
