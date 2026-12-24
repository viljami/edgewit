//! BM25 for the terms of a `keyword` field, as Lucene scores the term queries a fuzzy query rewrites to there: no
//! norms, so every document has length 1 and every term frequency 1, against the average number of values per
//! document (Lucene's `sumTotalTermFreq / docCount`, where a field without frequencies counts documents).

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, PoisonError},
};

use tantivy::{
    DocId, DocSet, Score, Searcher, SegmentReader, TERMINATED, Term,
    index::SegmentId,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
    schema::{Field, IndexRecordOption},
};

use super::super::{
    bm25::{Scored, Stats, f32_of},
    column::Columns,
};
use crate::{mapping::words::Weighing, stop::Pace};

/// Lucene's `BM25Similarity` defaults.
const K1: f32 = 1.2;
const B: f32 = 0.75;

/// The keyword terms to score, each with its weight (boosts times idf), in term order.
#[derive(Debug, Clone)]
pub struct KeywordTerms {
    pub field: Field,
    pub terms: Vec<(Term, f32)>,
    /// `1 / (k1 * ((1 - b) + b / avgdl))`: the norm of a document of length 1.
    pub norm_inverse: f32,
}

impl KeywordTerms {
    /// `BM25Similarity`'s cached norm for length 1, from the statistics of a keyword path; infinite where the boost alone
    /// counts.
    #[must_use]
    pub fn norm_inverse(stats: Stats) -> f32 {
        if stats.weighing == Weighing::Boost {
            return f32::INFINITY;
        }
        let avgdl = f32_of(as_f64(stats.sum_total_term_freq) / as_f64(stats.doc_count));
        1.0 / (K1 * ((1.0 - B) + B * 1.0 / avgdl))
    }

    fn scored(&self, reader: &SegmentReader) -> tantivy::Result<Scored> {
        let index = reader.inverted_index(self.field)?;
        let mut sums: BTreeMap<DocId, f64> = BTreeMap::new();
        let mut pace = Pace::default();
        for (term, weight) in &self.terms {
            let Some(mut postings) = index.read_postings(term, IndexRecordOption::Basic)? else {
                continue;
            };
            // Lucene's `BM25Scorer.score` with a frequency of 1.
            let score = weight - weight / (1.0 + self.norm_inverse);
            let mut doc = postings.doc();
            while doc != TERMINATED && !pace.late() {
                *sums.entry(doc).or_default() += f64::from(score);
                doc = postings.advance();
            }
        }
        Ok(Scored::new(
            sums.into_iter()
                .map(|(doc, sum)| (doc, f32_of(sum)))
                .collect(),
        ))
    }
}

impl Query for KeywordTerms {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for KeywordTerms {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let scored = self.scored(reader)?;
        if (boost - 1.0).abs() < f32::EPSILON {
            return Ok(Box::new(scored));
        }
        let mut docs = Vec::new();
        let mut scored = scored;
        while scored.doc() != TERMINATED {
            docs.push((scored.doc(), scored.score() * boost));
            scored.advance();
        }
        Ok(Box::new(Scored::new(docs)))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scored = self.scored(reader)?;
        if scored.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new(
            "sum of fuzzy keyword terms",
            scored.score(),
        ))
    }
}

/// The statistics of the keyword path `path` on `searcher`: documents with a value, and their distinct values
/// summed (each term's document frequency), deleted documents included, as Lucene keeps them.
///
/// # Errors
///
/// Any tantivy failure.
pub fn stats(searcher: &Searcher, field: Field, base: &[u8], path: &str) -> tantivy::Result<Stats> {
    let mut stats = Stats::default();
    let mut pace = Pace::default();
    for reader in searcher.segment_readers() {
        stats.doc_count += with_value(reader, path)?;
        let index = reader.inverted_index(field)?;
        let mut stream = index.terms().range().ge(base).into_stream()?;
        while !pace.late() && stream.advance() && stream.key().starts_with(base) {
            stats.sum_total_term_freq += u64::from(stream.value().doc_freq);
        }
    }
    Ok(stats)
}

/// How many documents of the segment have a keyword at `path`, read once per segment and path.
///
/// # Errors
///
/// Any tantivy failure.
pub fn with_value(reader: &SegmentReader, path: &str) -> tantivy::Result<u64> {
    static CACHE: Mutex<Option<HashMap<(SegmentId, String), u64>>> = Mutex::new(None);
    let key = (reader.segment_id(), path.to_owned());
    if let Some(found) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|cache| cache.get(&key))
    {
        return Ok(*found);
    }
    let columns = Columns::open(reader, path)?;
    let count = (0..reader.max_doc())
        .filter(|doc| match columns.only_text() {
            Some(column) => column.ords().values_for_doc(*doc).next().is_some(),
            None => !columns.texts(*doc).is_empty(),
        })
        .count();
    let count = u64::try_from(count).unwrap_or(u64::MAX);
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = cache.get_or_insert_with(HashMap::new);
    // Merged-away segments leave entries behind: start over now and then rather than grow without end.
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(key, count);
    Ok(count)
}

fn as_f64(value: u64) -> f64 {
    num_traits::AsPrimitive::as_(value)
}
