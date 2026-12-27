//! BM25 for the terms of a `keyword` field, as Lucene scores the term queries a fuzzy query rewrites to there: no
//! norms, so every document has length 1 and every term frequency 1, against the average number of values per
//! document (Lucene's `sumTotalTermFreq / docCount`, where a field without frequencies counts documents).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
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
use crate::stop::Pace;

/// The keyword terms to score, each with its score, which is the same in each document that has it, in term order.
#[derive(Debug, Clone)]
pub struct KeywordTerms {
    pub field: Field,
    pub terms: Vec<(Term, f32)>,
}

impl KeywordTerms {
    fn scored(&self, reader: &SegmentReader) -> tantivy::Result<Scored> {
        let index = reader.inverted_index(self.field)?;
        let mut sums: BTreeMap<DocId, f64> = BTreeMap::new();
        let mut pace = Pace::default();
        for (term, score) in &self.terms {
            let Some(mut postings) = index.read_postings(term, IndexRecordOption::Basic)? else {
                continue;
            };
            let mut doc = postings.doc();
            while doc != TERMINATED && !pace.late() {
                *sums.entry(doc).or_default() += f64::from(*score);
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
        let [documents, _] = with_value(reader, path)?;
        stats.doc_count += documents;
        let index = reader.inverted_index(field)?;
        let mut stream = index.terms().range().ge(base).into_stream()?;
        while !pace.late() && stream.advance() && stream.key().starts_with(base) {
            stats.sum_total_term_freq += u64::from(stream.value().doc_freq);
        }
    }
    Ok(stats)
}

/// How many documents of the segment have a keyword at `path`, and how many each of them has, added up: read once per
/// segment and path.
///
/// # Errors
///
/// Any tantivy failure.
pub fn with_value(reader: &SegmentReader, path: &str) -> tantivy::Result<[u64; 2]> {
    type Counts = HashMap<(SegmentId, String), [u64; 2]>;
    static CACHE: Mutex<Option<Counts>> = Mutex::new(None);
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
    let each = (0..reader.max_doc()).map(|doc| match columns.only_text() {
        Some(column) => {
            let ords: BTreeSet<u64> = column.ords().values_for_doc(doc).collect();
            ords.len()
        }
        None => columns.texts(doc).len(),
    });
    let count = each.fold([0, 0], |[documents, texts], held| {
        let held = u64::try_from(held).unwrap_or(u64::MAX);
        [documents + held.min(1), texts + held]
    });
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = cache.get_or_insert_with(HashMap::new);
    // Merged-away segments leave entries behind: start over now and then rather than grow without end.
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(key, count);
    Ok(count)
}
