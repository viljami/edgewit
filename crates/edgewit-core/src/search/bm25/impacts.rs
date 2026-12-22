//! Per-block score bounds of a term's postings, as Lucene's impacts give them: for every 128 postings, the last
//! document, the highest term frequency and the shortest length (as its encoded byte). A BM25 score grows with the
//! frequency and shrinks with the length, so the score of that frequency at that length bounds every score in the
//! block, computed with the same `f32` steps.
//!
//! Built from the postings and the lengths column the first time a segment's term is searched, then kept: a
//! segment never changes once written, and deletes leave its postings as they are.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use tantivy::{
    DocId, DocSet, SegmentReader, TERMINATED, Term, index::SegmentId, postings::Postings,
    schema::IndexRecordOption,
};

use super::{Norms, int_to_byte4};
use crate::stop::Pace;

/// Postings per block.
const BLOCK: usize = 128;

/// Terms in fewer documents are scored whole: skipping would save little.
pub const MIN_DOCS: u32 = 4096;

/// The cached tables past which the cache starts over.
const MAX_CACHED: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub last: DocId,
    pub max_freq: u32,
    /// The encoded length of the block's shortest document.
    pub min_length: u8,
}

/// The blocks of `term`'s postings in the segment `reader`, whose lengths `norms` holds; `None` when the term is
/// missing or rare.
///
/// # Errors
///
/// Any tantivy failure reading the postings.
pub fn blocks(
    reader: &SegmentReader,
    term: &Term,
    norms: Option<&Norms>,
) -> tantivy::Result<Option<Arc<Vec<Block>>>> {
    type Cache = BTreeMap<(SegmentId, u32, Vec<u8>), Arc<Vec<Block>>>;
    static CACHE: Mutex<Cache> = Mutex::new(BTreeMap::new());
    let key = (
        reader.segment_id(),
        term.field().field_id(),
        term.serialized_value_bytes().to_vec(),
    );
    if let Some(found) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Ok(Some(Arc::clone(found)));
    }
    let index = reader.inverted_index(term.field())?;
    let Some(mut postings) = index.read_postings(term, IndexRecordOption::WithFreqs)? else {
        return Ok(None);
    };
    if postings.size_hint() < MIN_DOCS {
        return Ok(None);
    }
    let built = Arc::new(build(&mut postings, norms));
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= MAX_CACHED {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&built));
    Ok(Some(built))
}

fn build(postings: &mut impl Postings, norms: Option<&Norms>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current: Option<Block> = None;
    let mut count = 0;
    let mut doc = postings.doc();
    while doc != TERMINATED {
        let length = int_to_byte4(norms.map_or(0, |norms| norms.first(doc)));
        let freq = postings.term_freq();
        let block = current.get_or_insert(Block {
            last: doc,
            max_freq: freq,
            min_length: length,
        });
        block.last = doc;
        block.max_freq = block.max_freq.max(freq);
        block.min_length = block.min_length.min(length);
        count += 1;
        if count == BLOCK {
            blocks.extend(current.take());
            count = 0;
        }
        doc = postings.advance();
    }
    blocks.extend(current);
    blocks
}

/// How one term's documents score: its weight (boosts and idf) and the lengths that scale it.
pub struct Scoring<'a> {
    pub weight: f32,
    pub norms: Option<&'a Norms>,
    pub cache: &'a [f32; 256],
}

impl Scoring<'_> {
    /// The encoded length of `doc`.
    fn length(&self, doc: DocId) -> u8 {
        int_to_byte4(self.norms.map_or(0, |norms| norms.first(doc)))
    }

    /// The score of `freq` occurrences at encoded length `length`, as the [`TextScorer`](super::scorer::TextScorer)
    /// gives it for one term.
    pub(super) fn score(&self, freq: u32, length: u8) -> f32 {
        let norm_inverse = self.cache[usize::from(length)];
        let freq: f32 = super::u32_f32(freq);
        super::f32_of(f64::from(
            self.weight - self.weight / (1.0 + freq * norm_inverse),
        ))
    }
}

/// Calls `callback` with each document of `term` whose score beats the threshold `callback` last returned (starting
/// from `threshold`), skipping every block whose bound does not.
///
/// # Errors
///
/// Any tantivy failure reading the postings.
pub fn prune(
    reader: &SegmentReader,
    term: &Term,
    blocks: &[Block],
    scoring: &Scoring<'_>,
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) -> tantivy::Result<()> {
    let index = reader.inverted_index(term.field())?;
    let Some(mut postings) = index.read_postings(term, IndexRecordOption::WithFreqs)? else {
        return Ok(());
    };
    let mut doc = postings.doc();
    let mut next = 0;
    let mut pace = Pace::default();
    while let Some(block) = blocks.get(next) {
        if doc == TERMINATED || pace.late() {
            break;
        }
        next += 1;
        if doc > block.last {
            continue;
        }
        if scoring.score(block.max_freq, block.min_length) <= threshold {
            // Seek once past every block in a row that cannot beat the threshold: a seek decodes the block it lands
            // in, so seeking block by block would decode each one skipped.
            let mut last = block.last;
            while let Some(skipped) = blocks.get(next)
                && scoring.score(skipped.max_freq, skipped.min_length) <= threshold
            {
                last = skipped.last;
                next += 1;
            }
            if next == blocks.len() {
                break;
            }
            doc = postings.seek(last.saturating_add(1));
            continue;
        }
        while doc != TERMINATED && doc <= block.last && !pace.late() {
            let found = scoring.score(postings.term_freq(), scoring.length(doc));
            if found > threshold {
                threshold = callback(doc, found);
            }
            doc = postings.advance();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
