//! An exact phrase that only the best hits are wanted from, as Lucene's `ExactPhraseMatcher` bounds it: a phrase
//! occurs in a document at most as often as its least frequent term there, so that frequency and the document's
//! length bound the score before any position is read. A document whose bound cannot beat the threshold is passed
//! over without reading its positions, which is most of the work.
//!
//! The documents of the common terms after the first are read into bit sets, as those of a
//! [`conjunction`](super::conjunction) are. When every term but the first is common, the first one's frequency bounds the
//! score alone, so the postings of the others are only sought for a document that can win.

use tantivy::{DocId, DocSet, TERMINATED};

use super::super::{Norms, f32_of, int_to_byte4};
use super::{ClauseDocs, conjunction::Docs};
use crate::stop::Pace;

/// The documents where the phrase `docs` occurs, whose terms after the first have the documents `common` when they are
/// common, each passed to `callback` when its score beats the threshold
/// `callback` last returned (starting from `threshold`). Scores are those [`TextScorer`](super::TextScorer) gives.
pub fn run(
    mut docs: ClauseDocs,
    common: &[Docs],
    norms: Option<&Norms>,
    cache: &[f32; 256],
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) {
    let mut doc = docs.postings.first().map_or(TERMINATED, DocSet::doc);
    let known = common.len() + 1 >= docs.postings.len();
    let mut pace = Pace::default();
    loop {
        if !known {
            doc = docs.candidate(doc);
        }
        if doc == TERMINATED || pace.late() {
            return;
        }
        if !common.iter().all(|docs| docs.contains(doc)) {
            doc = docs.advance_lead();
            continue;
        }
        let length = norms.map_or(0, |norms| norms.first(doc));
        let norm_inverse = cache[usize::from(int_to_byte4(length))];
        if known {
            if docs.bound(1, norm_inverse) <= threshold {
                doc = docs.advance_lead();
                continue;
            }
            // Every term has the document: the others move to it.
            docs.candidate(doc);
        }
        if docs.bound(docs.postings.len(), norm_inverse) > threshold {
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
