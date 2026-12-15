//! BM25 as Lucene 10 computes it for OpenSearch 3 (ADR 0011), over Edgewit's `_text` postings and `_norms` lengths:
//! the same statistics (deleted documents included), the same lossy length encoding (`SmallFloat.intToByte4`) and
//! the same `f32` arithmetic, so scores match OpenSearch's.
//!
//! A [`TextQuery`] scores clauses (single terms, or phrases) and sums the matching ones in `f32`, in clause order,
//! which gives OpenSearch's scores to the last bit.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use num_traits::AsPrimitive;
use tantivy::{
    DocId, DocSet, Score, Searcher, SegmentReader, TERMINATED, Term,
    columnar::{Column, DynamicColumn},
    index::SegmentId,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
    schema::IndexRecordOption,
};

use crate::store::NORMS;

mod impacts;
mod scorer;

use scorer::{Bounded, ClauseDocs, TextScorer};

/// Lucene's `BM25Similarity` defaults.
const K1: f32 = 1.2;
const B: f32 = 0.75;

/// Collection statistics of one `text` path: documents with at least one token, and all their tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub doc_count: u64,
    pub sum_total_term_freq: u64,
}

impl Stats {
    /// The statistics of `path` over every segment of `searcher`, deleted documents included, as Lucene keeps them
    /// until segments merge.
    #[must_use]
    pub fn collect(searcher: &Searcher, path: &str) -> Self {
        let mut stats = Self::default();
        for reader in searcher.segment_readers() {
            let lengths = Lengths::of(reader, path);
            stats.doc_count += lengths.with_text;
            stats.sum_total_term_freq += lengths.total;
        }
        stats
    }

    fn avgdl(self) -> f32 {
        f32_of(u64_f64(self.sum_total_term_freq) / u64_f64(self.doc_count))
    }

    /// Lucene's `idf`: `(float) Math.log(1 + (docCount - docFreq + 0.5) / (docFreq + 0.5))`.
    #[must_use]
    pub fn idf(self, doc_freq: u64) -> f32 {
        f32_of(idf_f64(doc_freq, self.doc_count))
    }

    /// The idf of a phrase: each term's `f32` idf, summed in `f64`, as Lucene's `idfExplain` for several terms.
    #[must_use]
    pub fn phrase_idf(self, doc_freqs: &[u64]) -> f32 {
        f32_of(
            doc_freqs
                .iter()
                .fold(0.0, |sum, &doc_freq| sum + f64::from(self.idf(doc_freq))),
        )
    }
}

fn idf_f64(doc_freq: u64, doc_count: u64) -> f64 {
    let (doc_freq, doc_count) = (u64_f64(doc_freq), u64_f64(doc_count));
    (1.0 + (doc_count - doc_freq + 0.5) / (doc_freq + 0.5)).ln()
}

/// The `_norms` column of `path` in a segment: tantivy keeps a JSON number as `i64` or `u64`.
enum Norms {
    I64(Column<i64>),
    U64(Column<u64>),
}

impl Norms {
    fn at(&self, doc: DocId) -> Option<i64> {
        match self {
            Self::I64(column) => column.first(doc),
            Self::U64(column) => column
                .first(doc)
                .and_then(|length| i64::try_from(length).ok()),
        }
    }

    fn first(&self, doc: DocId) -> i64 {
        match self {
            Self::I64(column) => column.first(doc).unwrap_or(0),
            Self::U64(column) => column
                .first(doc)
                .and_then(|length| i64::try_from(length).ok())
                .unwrap_or(0),
        }
    }
}

/// Documents with a `text` value at `path` but no tokens in it, in segments without deleted documents: those that
/// Lucene's hit count leaves out of an `exists` query, since it counts such a segment from the term statistics.
#[must_use]
pub fn uncounted(searcher: &Searcher, path: &str) -> u64 {
    searcher
        .segment_readers()
        .iter()
        .filter(|reader| !reader.has_deletes())
        .map(|reader| Lengths::of(reader, path).empty)
        .sum()
}

/// What a segment's lengths column of one text path holds, read once per segment and path: a segment never changes
/// once written, and deletes leave its columns as they are.
#[derive(Debug, Clone, Copy, Default)]
struct Lengths {
    /// Documents with text at the path, and their lengths summed.
    with_text: u64,
    total: u64,
    /// Documents whose text at the path has no terms.
    empty: u64,
}

impl Lengths {
    fn of(reader: &SegmentReader, path: &str) -> Self {
        static CACHE: Mutex<BTreeMap<(SegmentId, String), Lengths>> = Mutex::new(BTreeMap::new());
        let key = (reader.segment_id(), path.to_owned());
        if let Some(found) = CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return *found;
        }
        let mut lengths = Self::default();
        if let Some(column) = norms(reader, path) {
            for doc in 0..reader.max_doc() {
                match column.at(doc) {
                    Some(0) => lengths.empty += 1,
                    Some(length) => {
                        lengths.with_text += 1;
                        lengths.total += u64::try_from(length).unwrap_or(0);
                    }
                    None => {}
                }
            }
        }
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        // Merged-away segments leave entries behind: start over now and then rather than grow without end.
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key, lengths);
        lengths
    }
}

fn norms(reader: &SegmentReader, path: &str) -> Option<Norms> {
    reader
        .fast_fields()
        .dynamic_column_handles(&format!("{NORMS}.{path}"))
        .ok()?
        .into_iter()
        .find_map(|handle| match handle.open().ok()? {
            DynamicColumn::I64(column) => Some(Norms::I64(column)),
            DynamicColumn::U64(column) => Some(Norms::U64(column)),
            _ => None,
        })
}

/// One scoring clause: a term, or a phrase of terms at relative positions.
#[derive(Debug, Clone)]
pub struct Clause {
    /// The terms and their positions relative to the first.
    pub terms: Vec<(Term, u32)>,
    /// The clause's own boost; the query's boost multiplies it before the idf, as Lucene nests boosts.
    pub boost: f32,
    pub idf: f32,
    /// How far a phrase's terms may move from their places (`match_phrase`'s `slop`); 0 for the exact phrase.
    pub slop: u32,
}

/// Documents matching at least `minimum` of `clauses` in the `text` field `path` of `_text`.
#[derive(Debug, Clone)]
pub struct TextQuery {
    pub field: tantivy::schema::Field,
    pub path: String,
    pub clauses: Vec<Clause>,
    pub minimum: usize,
    pub stats: Stats,
}

impl Query for TextQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for TextQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.score_segment(reader, boost)?))
    }

    /// A single term skips the blocks of its postings that cannot beat the threshold (see [`impacts`]); an exact
    /// phrase reads positions only where its terms' frequencies could beat it (see [`scorer::phrase`]); a sloppy
    /// phrase, or several clauses that any may match, skip by their bounds together (see [`scorer::block_max`]); any
    /// other shape scores every match.
    fn for_each_pruning(
        &self,
        threshold: Score,
        reader: &SegmentReader,
        callback: &mut dyn FnMut(DocId, Score) -> Score,
    ) -> tantivy::Result<()> {
        if let [clause] = self.clauses.as_slice()
            && let [(term, _)] = clause.terms.as_slice()
        {
            let norms = norms(reader, &self.path);
            if let Some(blocks) = impacts::blocks(reader, term, norms.as_ref())? {
                let cache = norm_cache(self.stats.avgdl());
                let scoring = impacts::Scoring {
                    weight: clause.boost * clause.idf,
                    norms: norms.as_ref(),
                    cache: &cache,
                };
                return impacts::prune(reader, term, &blocks, &scoring, threshold, callback);
            }
        }
        if let [clause] = self.clauses.as_slice()
            && clause.terms.len() > 1
            && clause.slop == 0
        {
            let norms = norms(reader, &self.path);
            let cache = norm_cache(self.stats.avgdl());
            for docs in self.clause_docs(reader, 1.0)? {
                scorer::phrase(docs, norms.as_ref(), &cache, threshold, callback);
            }
            return Ok(());
        }
        // A minimum of 1 or none, or a single clause such as a sloppy phrase: any clause may match.
        if self.minimum <= 1 || self.clauses.len() == 1 {
            let norms = norms(reader, &self.path);
            let mut bounded = Vec::with_capacity(self.clauses.len());
            for (clause, docs) in self.clauses.iter().zip(self.clause_docs(reader, 1.0)?) {
                let mut blocks = Vec::with_capacity(clause.terms.len());
                for (term, _) in &clause.terms {
                    blocks.extend(impacts::blocks(reader, term, norms.as_ref())?);
                }
                bounded.push(Bounded { docs, blocks });
            }
            let cache = norm_cache(self.stats.avgdl());
            scorer::block_max(bounded, norms.as_ref(), &cache, threshold, callback);
            return Ok(());
        }
        let mut scorer = self.score_segment(reader, 1.0)?;
        let mut threshold = threshold;
        let mut doc = scorer.doc();
        while doc != TERMINATED {
            let score = scorer.score();
            if score > threshold {
                threshold = callback(doc, score);
            }
            doc = scorer.advance();
        }
        Ok(())
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.score_segment(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new("BM25", scorer.score()))
    }
}

impl TextQuery {
    fn score_segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<TextScorer> {
        Ok(TextScorer::new(
            self.clause_docs(reader, boost)?,
            self.minimum,
            norms(reader, &self.path),
            &norm_cache(self.stats.avgdl()),
        ))
    }

    /// Each clause's documents in the segment `reader`, in clause order.
    fn clause_docs(
        &self,
        reader: &SegmentReader,
        boost: Score,
    ) -> tantivy::Result<Vec<ClauseDocs>> {
        let index = reader.inverted_index(self.field)?;
        let mut clauses = Vec::with_capacity(self.clauses.len());
        for clause in &self.clauses {
            let option = if clause.terms.len() > 1 {
                IndexRecordOption::WithFreqsAndPositions
            } else {
                IndexRecordOption::WithFreqs
            };
            let mut postings = Vec::with_capacity(clause.terms.len());
            for (term, _) in &clause.terms {
                if let Some(found) = index.read_postings(term, option)? {
                    postings.push(found);
                } else {
                    postings.clear();
                    break;
                }
            }
            // Lucene's `BM25Scorer.weight`: the boosts, then the idf, in `f32`.
            let weight = boost * clause.boost * clause.idf;
            clauses.push(ClauseDocs::new(postings, clause.clone(), weight));
        }
        Ok(clauses)
    }
}

/// Reads each term's positions in the current document into `buffers`, one per term, reusing their memory.
fn read_positions(
    first: &mut tantivy::postings::SegmentPostings,
    rest: &mut [tantivy::postings::SegmentPostings],
    buffers: &mut Vec<Vec<u32>>,
) {
    use tantivy::postings::Postings;
    buffers.resize_with(rest.len() + 1, Vec::new);
    for (postings, buffer) in std::iter::once(first)
        .chain(rest.iter_mut())
        .zip(buffers.iter_mut())
    {
        postings.positions(buffer);
    }
}

fn sloppy_freq(
    first: &mut tantivy::postings::SegmentPostings,
    rest: &mut [tantivy::postings::SegmentPostings],
    clause: &Clause,
    buffers: &mut Vec<Vec<u32>>,
) -> f32 {
    read_positions(first, rest, buffers);
    let terms: Vec<(&[u32], u32, usize)> = buffers
        .iter()
        .zip(&clause.terms)
        .map(|(found, (term, offset))| {
            let id = clause
                .terms
                .iter()
                .position(|(other, _)| other == term)
                .unwrap_or(0);
            (found.as_slice(), *offset, id)
        })
        .collect();
    super::sloppy::freq(&terms, clause.slop)
}

/// How often the terms appear at their relative positions in the current document.
fn phrase_freq(
    first: &mut tantivy::postings::SegmentPostings,
    rest: &mut [tantivy::postings::SegmentPostings],
    terms: &[(Term, u32)],
    buffers: &mut Vec<Vec<u32>>,
) -> f32 {
    read_positions(first, rest, buffers);
    let Some((starts, others)) = buffers.split_first() else {
        return 0.0;
    };
    let offset0 = terms[0].1;
    let count = starts
        .iter()
        .filter_map(|&position| position.checked_sub(offset0))
        .filter(|&start| {
            others
                .iter()
                .zip(&terms[1..])
                .all(|(positions, (_, offset))| positions.binary_search(&(start + offset)).is_ok())
        })
        .count();
    u32::try_from(count).map_or(f32::MAX, u32_f32)
}

/// `BM25Similarity.scorer`'s cache: `1 / (k1 * ((1 - b) + b * length / avgdl))` for every encoded length.
fn norm_cache(avgdl: f32) -> [f32; 256] {
    let mut cache = [0.0_f32; 256];
    for (byte, slot) in (0_u8..=255).zip(cache.iter_mut()) {
        let length = u32_f32(byte4_to_int(byte));
        *slot = 1.0 / (K1 * ((1.0 - B) + B * length / avgdl));
    }
    cache
}

/// Lucene's `SmallFloat.intToByte4`: lengths up to 23 exactly, longer ones with 4 significant bits.
#[must_use]
pub fn int_to_byte4(length: i64) -> u8 {
    let length = u64::try_from(length)
        .unwrap_or(0)
        .min(u64::from(i32::MAX.unsigned_abs()));
    if length < NUM_FREE_VALUES {
        return u8::try_from(length).unwrap_or(0);
    }
    u8::try_from(NUM_FREE_VALUES + long_to_int4(length - NUM_FREE_VALUES)).unwrap_or(u8::MAX)
}

/// Lucene's `SmallFloat.byte4ToInt`.
#[must_use]
pub fn byte4_to_int(byte: u8) -> u32 {
    let value = u64::from(byte);
    let decoded = if value < NUM_FREE_VALUES {
        value
    } else {
        NUM_FREE_VALUES + int4_to_long(value - NUM_FREE_VALUES)
    };
    u32::try_from(decoded).unwrap_or(u32::MAX)
}

/// `255 - longToInt4(Integer.MAX_VALUE)`.
const NUM_FREE_VALUES: u64 = 24;

fn long_to_int4(value: u64) -> u64 {
    let bits = 64 - u64::from(value.leading_zeros());
    if bits < 4 {
        return value;
    }
    let shift = bits - 4;
    ((value >> shift) & 0x07) | ((shift + 1) << 3)
}

fn int4_to_long(value: u64) -> u64 {
    let bits = value & 0x07;
    match (value >> 3).checked_sub(1) {
        None => bits,
        Some(shift) => (bits | 0x08) << shift,
    }
}

/// The nearest `f32` (ties to even), as Java's `(float)` cast gives it: Rust's numeric cast rounds the same way.
#[must_use]
pub fn f32_of(value: f64) -> f32 {
    value.as_()
}

fn u64_f64(value: u64) -> f64 {
    value.as_()
}

fn u32_f32(value: u32) -> f32 {
    value.as_()
}

/// Documents and their scores, in order.
pub struct Scored {
    docs: Vec<(DocId, Score)>,
    at: usize,
}

impl Scored {
    #[must_use]
    pub fn new(docs: Vec<(DocId, Score)>) -> Self {
        Self { docs, at: 0 }
    }
}

impl DocSet for Scored {
    fn advance(&mut self) -> DocId {
        self.at += 1;
        self.doc()
    }

    fn doc(&self) -> DocId {
        self.docs.get(self.at).map_or(TERMINATED, |(doc, _)| *doc)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        let rest = self.docs.get(self.at..).unwrap_or_default();
        self.at += rest.partition_point(|(doc, _)| *doc < target);
        self.doc()
    }

    fn size_hint(&self) -> u32 {
        u32::try_from(self.docs.len()).unwrap_or(u32::MAX)
    }
}

impl Scorer for Scored {
    fn score(&mut self) -> Score {
        self.docs.get(self.at).map_or(0.0, |(_, score)| *score)
    }
}

#[cfg(test)]
mod tests;
