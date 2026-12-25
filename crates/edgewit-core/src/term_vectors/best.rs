//! The best words of a field (`filter`): those with the highest `tf * idf`, as OpenSearch's `TermVectorsFilter` picks them.

use std::collections::BTreeMap;

use super::split::{Place, times};
use crate::{
    error::IndexError,
    search::{bm25::f32_of, heap::Heap},
};

/// Which words count, and how many of them are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filter {
    pub max_num_terms: i32,
    pub min_term_freq: i32,
    pub max_term_freq: i32,
    pub min_doc_freq: i32,
    pub max_doc_freq: i32,
    pub min_word_length: i32,
    pub max_word_length: i32,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            max_num_terms: 25,
            min_term_freq: 0,
            max_term_freq: i32::MAX,
            min_doc_freq: 0,
            max_doc_freq: i32::MAX,
            min_word_length: 0,
            max_word_length: 0,
        }
    }
}

impl Filter {
    /// The best of `words` with their scores. `documents` have a word of the field, or the index has none; `with_word`
    /// counts those with one word. A word that the index lacks counts as in one document.
    ///
    /// # Errors
    /// What `with_word` fails with.
    pub fn best(
        &self,
        words: &BTreeMap<String, Vec<Place>>,
        documents: Option<u64>,
        with_word: impl Fn(&str) -> Result<u64, IndexError>,
    ) -> Result<BTreeMap<String, f32>, IndexError> {
        let limit = usize::try_from(self.max_num_terms)
            .unwrap_or(0)
            .min(words.len());
        let mut queue: Heap<f32, &String> = Heap::default();
        for (word, places) in words {
            let count = i32::try_from(times(places)).unwrap_or(i32::MAX);
            if self.is_noise(word, count) {
                continue;
            }
            let found = with_word(word)?.max(1);
            if !self.accepts(found) {
                continue;
            }
            let score = f32_of(f64::from(count)) * idf(found, documents.unwrap_or(1));
            if queue.entries().len() < limit {
                queue.add(score, word);
            } else if queue.first().is_some_and(|(least, _)| *least < score) {
                queue.replace_first((score, word));
            }
        }
        let best = queue.entries().iter();
        Ok(best
            .map(|(score, word)| ((*word).clone(), *score))
            .collect())
    }

    fn is_noise(&self, word: &str, times: i32) -> bool {
        let length = i32::try_from(word.encode_utf16().count()).unwrap_or(i32::MAX);
        length < self.min_word_length
            || (self.max_word_length > 0 && length > self.max_word_length)
            || times < self.min_term_freq
            || times > self.max_term_freq
    }

    fn accepts(&self, documents: u64) -> bool {
        let documents = i64::try_from(documents).unwrap_or(i64::MAX);
        (i64::from(self.min_doc_freq)..=i64::from(self.max_doc_freq)).contains(&documents)
    }
}

/// Lucene's `ClassicSimilarity.idf`.
fn idf(with_word: u64, documents: u64) -> f32 {
    let more = |count: u64| -> f64 { num_traits::AsPrimitive::as_(count + 1) };
    f32_of((more(documents) / more(with_word)).ln() + 1.0)
}

#[cfg(test)]
mod tests;
