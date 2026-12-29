//! Terms that must all match (`match` with `operator: AND`) when some are common: the rarest term leads, and each
//! other term in more than an eighth of the segment's documents is read once, whole, into a bit set, which the lead's
//! documents are checked against instead of seeking through that term's postings for each of them. Seeking a common term's postings
//! decodes nearly every block of it anyway, one seek at a time; reading them in order costs a fraction of that.
//!
//! Scores are summed exactly as [`TextScorer`](super::TextScorer) sums them, so the hits are the same.

use tantivy::{
    DocId, InvertedIndexReader, SegmentReader, TERMINATED, postings::TermInfo,
    schema::IndexRecordOption,
};

use super::super::{Norms, TextQuery, f32_of, int_to_byte4};
use super::ClauseDocs;
use crate::stop::Pace;

/// A term is common when it is in more than one in this many documents.
const COMMON: u32 = 8;

/// How many postings are read in the time of one seek, at least.
const SEEK: u32 = 32;

/// A set of documents, one bit each.
pub struct Docs(Vec<u64>);

impl Docs {
    fn with_max(max_doc: DocId) -> Self {
        Self(vec![0; usize::try_from(max_doc / 64 + 1).unwrap_or(0)])
    }

    /// Those of the term that `info` tells of, when it is common among the `max_doc` documents of its segment, and reading
    /// them all takes less than to seek each of the `lead` documents of another term.
    ///
    /// # Errors
    ///
    /// Any tantivy failure reading its postings.
    pub fn common(
        index: &InvertedIndexReader,
        info: &TermInfo,
        max_doc: DocId,
        lead: u32,
    ) -> tantivy::Result<Option<Self>> {
        if info.doc_freq <= max_doc / COMMON || info.doc_freq / SEEK > lead {
            return Ok(None);
        }
        let mut docs = Self::with_max(max_doc);
        let mut block = index.read_block_postings_from_terminfo(info, IndexRecordOption::Basic)?;
        while !block.docs().is_empty() {
            for &doc in block.docs() {
                docs.insert(doc);
            }
            block.advance();
        }
        Ok(Some(docs))
    }

    fn insert(&mut self, doc: DocId) {
        if let Some(word) = self
            .0
            .get_mut(usize::try_from(doc / 64).unwrap_or(usize::MAX))
        {
            *word |= 1 << (doc % 64);
        }
    }

    pub fn contains(&self, doc: DocId) -> bool {
        self.0
            .get(usize::try_from(doc / 64).unwrap_or(usize::MAX))
            .is_some_and(|word| word & (1 << (doc % 64)) != 0)
    }
}

/// The documents every clause of `clauses` matches, each passed to `callback` when its score beats the threshold
/// `callback` last returned (starting from `threshold`). `clauses[lead]` leads; `common[i]` holds the documents of
/// `clauses[i]` when it was read whole, and its postings are then only read at the documents that match.
pub fn run(
    mut clauses: Vec<ClauseDocs>,
    lead: usize,
    common: &[Option<Docs>],
    norms: Option<&Norms>,
    cache: &[f32; 256],
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) {
    // The other clauses not read whole are sought, the rarest first.
    let mut sought: Vec<usize> = (0..clauses.len())
        .filter(|&index| index != lead && common[index].is_none())
        .collect();
    sought.sort_by_key(|&index| clauses[index].size_hint());
    let sets: Vec<&Docs> = common.iter().flatten().collect();
    let Some(mut doc) = clauses.get(lead).map(|clause| clause.doc) else {
        return;
    };
    let mut pace = Pace::default();
    while doc != TERMINATED && !pace.late() {
        let mut next = doc.saturating_add(1);
        if sets.iter().all(|set| set.contains(doc)) {
            let mut agreed = doc;
            for &index in &sought {
                agreed = agreed.max(clauses[index].seek(doc));
            }
            if agreed == doc {
                for clause in &mut clauses {
                    clause.seek(doc);
                }
                let length = norms.map_or(0, |norms| norms.first(doc));
                let norm_inverse = cache[usize::from(int_to_byte4(length))];
                let score = f32_of(
                    clauses
                        .iter()
                        .map(|clause| f64::from(clause.score(norm_inverse)))
                        .sum(),
                );
                if score > threshold {
                    threshold = callback(doc, score);
                }
            } else {
                next = agreed;
            }
        }
        doc = clauses[lead].seek(next);
    }
}

/// Runs `query` through [`run`] when every clause is a single term that must match and at least one is common;
/// false, with nothing done, for any other query.
///
/// # Errors
///
/// Any tantivy failure reading the postings.
pub fn prune(
    query: &TextQuery,
    reader: &SegmentReader,
    threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) -> tantivy::Result<bool> {
    if query.clauses.len() < 2
        || query.minimum != query.clauses.len()
        || query.clauses.iter().any(|clause| clause.term().is_none())
    {
        return Ok(false);
    }
    let index = reader.inverted_index(query.field)?;
    let max_doc = reader.max_doc();
    let mut infos = Vec::with_capacity(query.clauses.len());
    for clause in &query.clauses {
        let Some(info) = index.get_term_info(&clause.terms[0].0)? else {
            return Ok(false);
        };
        infos.push(info);
    }
    let lead = (0..infos.len())
        .min_by_key(|&index| infos[index].doc_freq)
        .unwrap_or(0);
    let mut common = Vec::with_capacity(infos.len());
    for (number, info) in infos.iter().enumerate() {
        common.push(if number == lead {
            None
        } else {
            Docs::common(&index, info, max_doc, infos[lead].doc_freq)?
        });
    }
    if common.iter().all(Option::is_none) {
        return Ok(false);
    }
    let norms = query.norms(reader);
    let cache = query.stats.norm_cache();
    run(
        query.clause_docs(reader, 1.0)?,
        lead,
        &common,
        norms.as_ref(),
        &cache,
        threshold,
        callback,
    );
    Ok(true)
}

#[cfg(test)]
mod tests;
