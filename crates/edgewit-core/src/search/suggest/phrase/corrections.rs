//! The likeliest texts of the candidates for each word: OpenSearch's `CandidateScorer` and `Correction`.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/suggest/phrase/CandidateScorer.java>

use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
};

use num_traits::AsPrimitive;

use super::{
    candidates::{Candidate, Slot},
    likelihood::Likelihood,
};
use crate::{error::IndexError, stop::Pace};

/// A text: a candidate for each word, and how likely it is.
#[derive(Debug, Clone)]
pub struct Correction<'s> {
    score: f64,
    words: Vec<&'s Candidate>,
}

impl Correction<'_> {
    pub fn shown_score(&self) -> f32 {
        self.score.as_()
    }

    /// The words with a space between them, and `tags` around those that the given text does not have.
    pub fn text(&self, tags: Option<&(String, String)>) -> String {
        let mut text = String::new();
        let mut before = true;
        for (at, word) in self.words.iter().enumerate() {
            if at > 0 {
                text.push(' ');
            }
            let after = self.words.get(at + 1).is_none_or(|next| next.given);
            match tags {
                Some((start, end)) if !word.given => {
                    if before {
                        text.push_str(start);
                    }
                    text.push_str(&word.text);
                    if after {
                        text.push_str(end);
                    }
                }
                _ => text.push_str(&word.text),
            }
            before = word.given;
        }
        text
    }
}

impl PartialEq for Correction<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Correction<'_> {}

impl PartialOrd for Correction<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The likelier text is the greater one, then the first in the alphabet.
impl Ord for Correction<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let by_score = self.score.total_cmp(&other.score);
        by_score.then_with(|| {
            let theirs = other.words.iter().map(|word| &word.text);
            theirs.cmp(self.words.iter().map(|word| &word.text))
        })
    }
}

/// Tries every text that has a candidate for some of its words.
pub struct Search<'s> {
    likelihood: &'s Likelihood<'s>,
    slots: &'s [Slot],
    /// How many texts to find.
    count: usize,
    /// What a text must score above.
    cutoff: f64,
    /// The best texts so far, the least likely on top.
    best: BinaryHeap<Reverse<Correction<'s>>>,
    pace: Pace,
}

impl<'s> Search<'s> {
    pub fn new(likelihood: &'s Likelihood<'s>, slots: &'s [Slot], count: usize) -> Self {
        Self {
            likelihood,
            slots,
            count,
            cutoff: 0.0,
            best: BinaryHeap::new(),
            pace: Pace::default(),
        }
    }

    /// How likely the text is as it is.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn score_of_the_text(&self) -> Result<f64, IndexError> {
        let mut path = Vec::with_capacity(self.slots.len());
        let mut score = 0.0;
        for slot in self.slots {
            path.push(&slot.given);
            score += self.likelihood.of_last(&path)?;
        }
        Ok(score.exp())
    }

    /// The likeliest texts first, each above `cutoff` and with at most `errors` changed words, or below 1 that share
    /// of them.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn best(mut self, cutoff: f64, errors: f32) -> Result<Vec<Correction<'s>>, IndexError> {
        self.cutoff = cutoff;
        let words: f32 = self.slots.len().as_();
        let errors = if errors >= 1.0 {
            errors
        } else {
            (errors * words + 0.5).floor()
        };
        self.walk(errors.max(1.0).as_())?;
        let mut best: Vec<_> = self.best.into_iter().map(|Reverse(found)| found).collect();
        best.sort_by(|a, b| b.cmp(a));
        Ok(best)
    }

    /// Offers every text with at most `errors` changed words.
    fn walk(&mut self, errors: usize) -> Result<(), IndexError> {
        let slots = self.slots;
        let mut path: Vec<&'s Candidate> = Vec::with_capacity(slots.len());
        // For each word of `path` and the next one: which one to try, how many may still change, and the score so far.
        let mut steps = vec![(0, errors, 0.0)];
        while let Some((next, errors, score)) = steps.last_mut() {
            let (tried, errors, score) = (*next, *errors, *score);
            *next += 1;
            let word = slots.get(path.len()).and_then(|slot| match tried {
                0 => Some(&slot.given),
                _ if errors == 0 => None,
                _ => slot.candidates.get(tried - 1),
            });
            let Some(word) = word.filter(|_| !self.pace.late()) else {
                steps.pop();
                path.pop();
                continue;
            };
            path.push(word);
            let score = score + self.likelihood.of_last(&path)?;
            if path.len() == slots.len() {
                self.offer(&path, score.exp());
                path.pop();
            } else {
                steps.push((0, errors - usize::from(tried > 0), score));
            }
        }
        Ok(())
    }

    fn offer(&mut self, path: &[&'s Candidate], score: f64) {
        let full = self.best.len() >= self.count;
        let least = self.best.peek().map_or(0.0, |Reverse(worst)| worst.score);
        // A score that is not a number is above nothing.
        let likely = score > self.cutoff && !(full && score < least);
        if !likely {
            return;
        }
        let words = path.to_vec();
        self.best.push(Reverse(Correction { score, words }));
        if self.best.len() > self.count {
            self.best.pop();
        }
    }
}
