//! A word in several fields that count as one, scored as Lucene's `CombinedFieldQuery` does: how often the word is there,
//! and how long the texts are, are added up over the fields, each as many times as its field weighs.

use num_traits::AsPrimitive;
use tantivy::{
    DocId, DocSet, Score, Searcher, SegmentReader, TERMINATED, Term,
    postings::{Postings, SegmentPostings},
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
    schema::IndexRecordOption,
};

use super::{
    Norms, Stats, byte4_to_int, explain::Scored, int_to_byte4, norms, u32_f32, u64_f64,
    weigher::Weigher,
};
use crate::similarity::{Held, Length};

/// Whether a document of the shard has a text at `path`.
#[must_use]
pub fn has_texts(searcher: &Searcher, path: &str) -> bool {
    let mut readers = searcher.segment_readers().iter();
    readers.any(|reader| norms(reader, path, Length::Places).is_some())
}

impl Stats {
    /// Adds the `words` of a field, each as many times as the field weighs.
    pub fn add_words(&mut self, words: u64, weight: f32) {
        self.sum_total_term_freq = added(self.sum_total_term_freq, words, weight);
    }
}

/// `sum` and `words`, each as many times as its field weighs. As in Lucene, the sum is a whole number each time.
#[must_use]
pub fn added(sum: u64, words: u64, weight: f32) -> u64 {
    (u64_f64(sum) + f64::from(weight) * u64_f64(words)).as_()
}

/// One of the fields, and the word in it.
#[derive(Debug, Clone)]
pub struct Field {
    pub path: String,
    pub weight: f32,
    pub term: Term,
    /// How long its texts are.
    pub length: Length,
}

#[derive(Debug, Clone)]
pub struct CombinedQuery {
    pub field: tantivy::schema::Field,
    pub fields: Vec<Field>,
    pub idf: f32,
    /// How many documents hold the word, in the field where most do, and how often all have it, by what they weigh.
    pub held: Held,
    /// Those of the fields together.
    pub stats: Stats,
    /// The query as Lucene shows it.
    pub shown: String,
}

impl Query for CombinedQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for CombinedQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.open(reader, boost)?))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.open(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "Document #({doc}) does not match"
            )));
        }
        Ok(self.stats.explain(&Scored {
            shown: &self.shown,
            similarity: "",
            doc,
            score: scorer.score(),
            boost: 1.0,
            idf: self.idf,
            held: &[self.held],
            is_sum: false,
            freq: scorer.freq(),
            freq_name: "termFreq",
            length: scorer.length(),
        }))
    }
}

impl CombinedQuery {
    fn open(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<CombinedScorer> {
        let index = reader.inverted_index(self.field)?;
        let mut found = Vec::with_capacity(self.fields.len());
        let mut lengths = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            let postings = index.read_postings(&field.term, IndexRecordOption::WithFreqs)?;
            found.extend(postings.map(|postings| (postings, field.weight)));
            lengths.extend(
                norms(reader, &field.path, field.length).map(|norms| (norms, field.weight)),
            );
        }
        let mut scorer = CombinedScorer {
            found,
            lengths,
            weigher: Weigher::of(&self.stats, &[self.held], (boost, self.idf)),
            doc: 0,
        };
        scorer.settle();
        Ok(scorer)
    }
}

struct CombinedScorer {
    /// The documents of the word in each field that has it, and what the field weighs.
    found: Vec<(SegmentPostings, f32)>,
    lengths: Vec<(Norms, f32)>,
    weigher: Weigher,
    doc: DocId,
}

impl CombinedScorer {
    /// Goes to the first document that any field is at.
    fn settle(&mut self) -> DocId {
        let docs = self.found.iter().map(|(postings, _)| postings.doc());
        self.doc = docs.min().unwrap_or(TERMINATED);
        self.doc
    }

    fn freq(&self) -> f32 {
        let here = self
            .found
            .iter()
            .filter(|(postings, _)| postings.doc() == self.doc);
        here.fold(0.0, |sum, (postings, weight)| {
            sum + u32_f32(postings.term_freq()) * weight
        })
    }

    /// How long the texts are together, as Lucene would keep it.
    fn length(&self) -> u8 {
        let sum = self.lengths.iter().fold(0.0_f32, |sum, (norms, weight)| {
            sum + weight * u32_f32(byte4_to_int(int_to_byte4(norms.first(self.doc))))
        });
        int_to_byte4((f64::from(sum) + 0.5).floor().as_())
    }
}

impl DocSet for CombinedScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.seek(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        for (postings, _) in &mut self.found {
            if postings.doc() < target {
                postings.seek(target);
            }
        }
        self.settle()
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let hints = self.found.iter().map(|(postings, _)| postings.size_hint());
        hints.fold(0, u32::saturating_add)
    }
}

impl Scorer for CombinedScorer {
    fn score(&mut self) -> Score {
        self.weigher.score(self.freq(), self.length())
    }
}
