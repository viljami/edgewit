//! An exact phrase that only the best hits are wanted from, as Lucene's `ExactPhraseMatcher` bounds it: a phrase
//! occurs in a document at most as often as its least frequent term there, so that frequency and the document's
//! length bound the score before any position is read. A document whose bound cannot beat the threshold is passed
//! over without reading its positions, which is most of the work.

use tantivy::{DocId, DocSet, TERMINATED, postings::Postings};

use super::super::{Norms, f32_of, int_to_byte4, u32_f32};
use super::ClauseDocs;
use crate::stop::Pace;

/// The documents where the phrase `docs` occurs, each passed to `callback` when its score beats the threshold
/// `callback` last returned (starting from `threshold`). Scores are those [`TextScorer`](super::TextScorer) gives.
pub fn run(
    mut docs: ClauseDocs,
    norms: Option<&Norms>,
    cache: &[f32; 256],
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) {
    let mut doc = docs.postings.first().map_or(TERMINATED, DocSet::doc);
    let mut pace = Pace::default();
    loop {
        doc = docs.candidate(doc);
        if doc == TERMINATED || pace.late() {
            return;
        }
        let length = norms.map_or(0, |norms| norms.first(doc));
        let norm_inverse = cache[usize::from(int_to_byte4(length))];
        let most = docs.postings.iter().map(Postings::term_freq).min();
        docs.freq = u32_f32(most.unwrap_or(0));
        if f32_of(f64::from(docs.score(norm_inverse))) > threshold {
            docs.freq = docs.freq_here();
            let score = f32_of(f64::from(docs.score(norm_inverse)));
            if docs.freq > 0.0 && score > threshold {
                threshold = callback(doc, score);
            }
        }
        doc = docs.advance_lead();
    }
}

#[cfg(test)]
mod tests;
