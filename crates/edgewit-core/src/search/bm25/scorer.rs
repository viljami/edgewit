//! A [`TextQuery`](super::TextQuery)'s matches in one segment, found one document at a time from the postings:
//! nothing is gathered or sorted up front, a collector that stops early stops reading, and when every clause must
//! match, the clauses leapfrog to each other's documents instead of reading every posting of each.

use tantivy::{DocId, DocSet, Score, TERMINATED, postings::Postings, query::Scorer};

mod block_max;
pub mod conjunction;
mod phrase;

pub use block_max::{Bounded, run as block_max};
pub use phrase::run as phrase;

use super::{
    Clause, Norms, f32_of, int_to_byte4,
    places::{Place, phrase_freq, shared, sloppy_freq},
    u32_f32,
};
use crate::{similarity::Terms, stop::Pace};

/// One clause's documents: a term's, or those where a phrase's terms all occur (in order, within the slop).
pub struct ClauseDocs {
    /// One per place of the clause; the first leads.
    postings: Vec<Place>,
    clause: Clause,
    /// The places that may hold the same term, for a sloppy phrase.
    shared: Vec<usize>,
    /// Lucene's `BM25Scorer.weight`: the boosts, then the idf, in `f32`.
    weight: f32,
    /// What scores the clause instead of its weight, with a formula other than BM25.
    terms: Option<Terms>,
    doc: DocId,
    freq: f32,
    /// Each term's positions in the document being checked, kept to reuse their memory.
    positions: Vec<Vec<u32>>,
}

impl ClauseDocs {
    /// Positioned on the first match; with no postings (a term missing from the segment) the clause matches nothing.
    pub fn new(postings: Vec<Place>, clause: Clause, weight: f32, terms: Option<Terms>) -> Self {
        let mut docs = Self {
            postings,
            shared: shared(&clause),
            clause,
            weight,
            terms,
            doc: 0,
            freq: 0.0,
            positions: Vec::new(),
        };
        let first = docs.postings.first().map_or(TERMINATED, DocSet::doc);
        docs.settle(first);
        docs
    }

    /// From the lead's document `doc`, moves to the first document at or after it where the clause matches.
    fn settle(&mut self, mut doc: DocId) -> DocId {
        if let [single] = self.postings.as_slice() {
            // A term: every document of its postings matches.
            self.doc = doc;
            if doc != TERMINATED {
                self.freq = u32_f32(single.term_freq());
            }
            return doc;
        }
        let mut pace = Pace::default();
        loop {
            doc = self.candidate(doc);
            if doc == TERMINATED {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            let freq = self.freq_here();
            if freq > 0.0 {
                self.doc = doc;
                self.freq = freq;
                return doc;
            }
            if pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            doc = self.advance_lead();
        }
    }

    /// From the lead's document `doc`, the first document at or after it that holds every term, in any places.
    fn candidate(&mut self, mut doc: DocId) -> DocId {
        let Some((first, rest)) = self.postings.split_first_mut() else {
            return TERMINATED;
        };
        let mut pace = Pace::default();
        while doc != TERMINATED && !pace.late() {
            // Leapfrog: the lead's next document that every other term has too.
            let target = rest.iter_mut().fold(doc, |target, other| {
                if other.doc() < target {
                    other.seek(target);
                }
                target.max(other.doc())
            });
            if target == doc {
                return doc;
            }
            doc = first.seek(target);
        }
        TERMINATED
    }

    /// How often the terms occur in their places in the document every term is on.
    fn freq_here(&mut self) -> f32 {
        match self.postings.as_mut_slice() {
            [] => 0.0,
            [one] => u32_f32(one.term_freq()),
            places if self.clause.slop > 0 => {
                sloppy_freq(places, &self.clause, &self.shared, &mut self.positions)
            }
            places => phrase_freq(places, &self.clause.terms, &mut self.positions),
        }
    }

    /// How often the clause occurs in `doc`, or `None` where it does not match (`_explain`, ADR 0045).
    pub fn freq_at(&mut self, doc: DocId) -> Option<f32> {
        (self.seek(doc) == doc).then_some(self.freq)
    }

    fn advance_lead(&mut self) -> DocId {
        self.postings
            .first_mut()
            .map_or(TERMINATED, DocSet::advance)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        let Some(first) = self.postings.first_mut() else {
            return TERMINATED;
        };
        // The next document is the common step: advancing is cheaper than a seek, which consults the skip list.
        let doc = if target == self.doc + 1 {
            first.advance()
        } else {
            first.seek(target)
        };
        self.settle(doc)
    }

    fn size_hint(&self) -> u32 {
        self.postings
            .iter()
            .map(DocSet::size_hint)
            .min()
            .unwrap_or(0)
    }

    /// The clause's score at its current document, whose length is kept as `length`.
    pub fn score_at(&self, length: u8, cache: &[f32; 256]) -> f32 {
        match &self.terms {
            Some(terms) => terms.score(self.freq, length),
            None => self.score(cache[usize::from(length)]),
        }
    }

    /// The clause's score by BM25 at its current document, whose length decodes through `norm_inverse`.
    pub fn score(&self, norm_inverse: f32) -> f32 {
        self.weight - self.weight / (1.0 + self.freq * norm_inverse)
    }
}

/// The documents where at least `minimum` clauses match, scored as the sum of their clauses' scores in clause
/// order.
pub struct TextScorer {
    clauses: Vec<ClauseDocs>,
    /// The clauses from the fewest documents to the most: when every clause must match, the rarest leads.
    rarest: Vec<usize>,
    minimum: usize,
    norms: Option<Norms>,
    cache: [f32; 256],
    doc: DocId,
    score: Score,
}

impl TextScorer {
    /// Positioned on the first match.
    pub fn new(
        clauses: Vec<ClauseDocs>,
        minimum: usize,
        norms: Option<Norms>,
        cache: &[f32; 256],
    ) -> Self {
        let mut rarest: Vec<usize> = (0..clauses.len()).collect();
        rarest.sort_by_key(|&index| clauses[index].size_hint());
        let mut scorer = Self {
            clauses,
            rarest,
            minimum: minimum.max(1),
            norms,
            cache: *cache,
            doc: 0,
            score: 0.0,
        };
        scorer.next_from(0);
        scorer
    }

    fn next_from(&mut self, mut target: DocId) -> DocId {
        if let [clause] = self.clauses.as_mut_slice() {
            let doc = clause.seek(target);
            if doc != TERMINATED {
                let length = self.norms.as_ref().map_or(0, |norms| norms.first(doc));
                self.score = clause.score_at(int_to_byte4(length), &self.cache);
            }
            self.doc = doc;
            return doc;
        }
        let mut pace = Pace::default();
        loop {
            let doc = if self.minimum >= self.clauses.len() {
                self.all_from(target)
            } else {
                self.clauses
                    .iter_mut()
                    .map(|clause| clause.seek(target))
                    .min()
                    .unwrap_or(TERMINATED)
            };
            if doc == TERMINATED {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            let matched = self
                .clauses
                .iter()
                .filter(|clause| clause.doc == doc)
                .count();
            if pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            if matched < self.minimum {
                target = doc + 1;
                continue;
            }
            let length = self.norms.as_ref().map_or(0, |norms| norms.first(doc));
            let length = int_to_byte4(length);
            let sum: f64 = self
                .clauses
                .iter()
                .filter(|clause| clause.doc == doc)
                .map(|clause| f64::from(clause.score_at(length, &self.cache)))
                .sum();
            self.doc = doc;
            self.score = f32_of(sum);
            return doc;
        }
    }

    /// The first document at or after `target` that every clause matches, the rarest clause leading.
    fn all_from(&mut self, mut target: DocId) -> DocId {
        let mut pace = Pace::default();
        loop {
            if pace.late() {
                return TERMINATED;
            }
            let mut agreed = true;
            for &index in &self.rarest {
                let doc = self.clauses[index].seek(target);
                if doc > target {
                    target = doc;
                    agreed = false;
                }
            }
            if agreed || target == TERMINATED {
                return target;
            }
        }
    }
}

impl DocSet for TextScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.next_from(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.next_from(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let sizes = self.clauses.iter().map(ClauseDocs::size_hint);
        if self.minimum >= self.clauses.len() {
            sizes.min().unwrap_or(0)
        } else {
            sizes.fold(0, u32::saturating_add)
        }
    }
}

impl Scorer for TextScorer {
    fn score(&mut self) -> Score {
        self.score
    }
}

#[cfg(test)]
mod tests;
