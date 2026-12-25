//! Which `nested` objects of a document a [`TextQuery`] matches, and their scores, told from the positions of its words
//! (ADR 0274).

use tantivy::{DocId, Score, SegmentReader, schema::IndexRecordOption};

use super::{
    Norms, TextQuery, f32_of,
    norms::{self, InObjects},
    scorer::ClauseDocs,
};
use crate::{search::nested::MOST_OBJECTS, similarity::Length};

/// A query on the texts of objects, in one segment.
pub struct ByObject {
    clauses: Vec<ClauseDocs>,
    minimum: usize,
    cache: [f32; 256],
    /// The lengths of the texts of whole documents.
    norms: Option<Norms>,
    objects: Option<InObjects>,
}

impl ByObject {
    /// # Errors
    ///
    /// Any failure to read the postings.
    pub fn open(query: &TextQuery, reader: &SegmentReader) -> tantivy::Result<Self> {
        Ok(Self {
            clauses: query.clause_docs_with(
                reader,
                1.0,
                IndexRecordOption::WithFreqsAndPositions,
            )?,
            minimum: query.minimum.max(1),
            cache: query.stats.norm_cache(),
            norms: norms::norms(reader, &query.path, Length::Places),
            objects: InObjects::open(reader, &query.path),
        })
    }

    /// The score of each object of `doc`, `None` for one that does not match; no object at all when none has a text.
    /// `None` when `doc` does not tell its objects apart. Documents are asked for in order.
    pub fn scores(&mut self, doc: DocId) -> Option<Vec<Option<Score>>> {
        if self.norms.as_ref().is_none_or(|norms| !norms.has(doc)) {
            return Some(Vec::new());
        }
        let (places, lengths) = self.objects.as_ref()?.of(doc);
        if places.is_empty() || places.len() > MOST_OBJECTS || places.len() != lengths.len() {
            return None;
        }
        let mut found = vec![(0, 0.0_f64); places.len()];
        let is_alone = self.clauses.len() == 1;
        for clause in &mut self.clauses {
            if !clause.places_at(doc) {
                continue;
            }
            let mut start = 0;
            for ((places, length), (matched, sum)) in places.iter().zip(&lengths).zip(&mut found) {
                let end = start + places;
                if let Some(score) = clause.score_within(start..end, *length, &self.cache) {
                    *matched += 1;
                    *sum += f64::from(score);
                }
                start = end;
            }
        }
        let minimum = if is_alone { 1 } else { self.minimum };
        let found = found.into_iter();
        Some(
            found
                .map(|(matched, sum)| (matched >= minimum).then(|| f32_of(sum)))
                .collect(),
        )
    }
}
