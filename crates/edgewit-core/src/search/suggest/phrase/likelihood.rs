//! How likely a word is after the ones before it: OpenSearch's `WordScorer` and its smoothing models.
//! <https://github.com/opensearch-project/OpenSearch/tree/3.10.1/server/src/main/java/org/opensearch/search/suggest/phrase>

use num_traits::AsPrimitive;

use super::{Phrase, candidates::Candidate};
use crate::{error::IndexError, search::suggest::words::Words};

/// `smoothing`: what words get that are never after each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Smoothing {
    /// The likelihood of fewer words, times `discount`.
    StupidBackoff { discount: f64 },
    /// As if everything was there `alpha` times more.
    Laplace { alpha: f64 },
    /// Three words, two words and one word, each with its share.
    Linear {
        trigram: f64,
        bigram: f64,
        unigram: f64,
    },
}

impl Default for Smoothing {
    fn default() -> Self {
        Self::StupidBackoff {
            discount: f64::from(0.4_f32),
        }
    }
}

/// Keeps a division by a count of 0 apart from one by 1.
const TINY: f64 = 0.000_000_000_01;

/// How likely the words of a field are.
pub struct Likelihood<'a> {
    words: &'a Words<'a>,
    smoothing: Smoothing,
    separator: &'a str,
    /// How likely a word is right that the field has.
    right: f64,
    gram_size: usize,
    /// How many words the field has, and how many different ones.
    total: f64,
    different: f64,
}

impl<'a> Likelihood<'a> {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn new(
        phrase: &'a Phrase,
        words: &'a Words<'a>,
        gram_size: usize,
    ) -> Result<Self, IndexError> {
        Ok(Self {
            words,
            smoothing: phrase.smoothing,
            separator: &phrase.separator,
            right: phrase.likelihood,
            gram_size,
            total: words.total.as_(),
            different: words.different()?.as_(),
        })
    }

    /// The logarithm of how likely the last word of `path` is after those before it, and in place of the text's word.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of_last(&self, path: &[&Candidate]) -> Result<f64, IndexError> {
        let (word, likely) = match path {
            [] => return Ok(0.0),
            [word] => (word, self.one(word)?),
            [.., word] if self.gram_size == 1 => (word, self.one(word)?),
            [first, word] => (word, self.two(word, first)?),
            [.., first, word] if self.gram_size == 2 => (word, self.two(word, first)?),
            [.., first, second, word] => (word, self.three(word, second, first)?),
        };
        let as_is = word.alike.to_bits() == 1.0_f64.to_bits();
        let right = if as_is { self.right } else { word.alike };
        Ok((right * likely).log10())
    }

    /// How often `words` are after each other.
    fn count(&self, words: &[&Candidate]) -> Result<f64, IndexError> {
        let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        Ok(self.words.count(&words.join(self.separator))?.as_())
    }

    fn one(&self, word: &Candidate) -> Result<f64, IndexError> {
        let count = self.count(&[word])?;
        Ok(match self.smoothing {
            Smoothing::Laplace { alpha } => (alpha + count) / (self.total + alpha * self.different),
            _ => (1.0 + count) / (self.total + self.different),
        })
    }

    /// `word` after `first`.
    fn two(&self, word: &Candidate, first: &Candidate) -> Result<f64, IndexError> {
        let count = self.count(&[first, word])?;
        let of_first: f64 = first.count.as_();
        Ok(match self.smoothing {
            Smoothing::StupidBackoff { discount } if count < 1.0 => discount * self.one(word)?,
            Smoothing::StupidBackoff { .. } => count / (of_first + TINY),
            Smoothing::Laplace { alpha } => (alpha + count) / (of_first + alpha * self.different),
            Smoothing::Linear { unigram, .. } if count < 1.0 => unigram * self.one(word)?,
            Smoothing::Linear {
                bigram, unigram, ..
            } => bigram * (count / (0.5 + of_first)) + unigram * self.one(word)?,
        })
    }

    /// `word` after `second`, which is after `first`.
    fn three(
        &self,
        word: &Candidate,
        second: &Candidate,
        first: &Candidate,
    ) -> Result<f64, IndexError> {
        Ok(match self.smoothing {
            Smoothing::StupidBackoff { discount } => {
                let two = self.count(&[second, word])?;
                if two < 1.0 {
                    return Ok(discount * self.one(word)?);
                }
                let three = self.count(&[first, second, word])?;
                if three < 1.0 {
                    let of_second: f64 = second.count.as_();
                    return Ok(discount * (two / (of_second + TINY)));
                }
                three / (two + TINY)
            }
            Smoothing::Laplace { alpha } => {
                let three = self.count(&[first, second, word])?;
                let two = self.count(&[second, word])?;
                (alpha + three) / (two + alpha * self.different)
            }
            // As in OpenSearch, which looks the words up in the wrong order.
            Smoothing::Linear { trigram, .. } => {
                let three = self.count(&[word, second, first])?;
                let two = self.two(word, second)?;
                if three < 1.0 {
                    return Ok(two);
                }
                trigram * (three / (1.0 + self.count(&[word, second])?)) + two
            }
        })
    }
}
