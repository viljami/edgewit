//! What the index knows of a word: how many documents have it, how often, and where in each of them it is.

use num_traits::AsPrimitive;
use tantivy::{
    DocId, DocSet, SegmentReader, Term,
    postings::{Postings, SegmentPostings},
    schema::IndexRecordOption,
};

use crate::{
    fields,
    mapping::FieldType,
    search::{
        compile::{Context, flag, keyword_term},
        text::{doc_freq, stats_of, text_term, total_freq},
    },
};

/// A word of a field on a shard.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    term: Term,
    /// How many documents have it. The other two are 0 as well when none does.
    pub documents: f32,
    /// How rare it is, by Lucene's `ClassicSimilarity`.
    pub idf: f32,
    /// How often all documents together have it.
    pub occurrences: f32,
}

impl Word {
    /// The word `text` of the field at `path`.
    pub fn new(ctx: &Context<'_>, path: &str, text: &str) -> Self {
        let is_text = matches!(fields::lookup(ctx.mappings, path), Some(FieldType::Text(_)));
        let term = if is_text {
            text_term(ctx, path, text)
        } else {
            keyword_term(ctx, path, text)
        };
        let documents = doc_freq(ctx, &term);
        if documents == 0 {
            return Self {
                term,
                documents: 0.0,
                idf: 0.0,
                occurrences: 0.0,
            };
        }
        let (all, occurrences) = if is_text {
            (stats_of(ctx, path).doc_count, total_freq(ctx, &term))
        } else {
            (flag::with_texts(ctx, path)[0], documents)
        };
        let ratio: f64 = AsPrimitive::<f64>::as_(all + 1) / AsPrimitive::<f64>::as_(documents + 1);
        Self {
            term,
            documents: documents.as_(),
            idf: (ratio.ln() + 1.0).as_(),
            occurrences: occurrences.as_(),
        }
    }

    /// Where the word is in a segment; `None` when it is not there.
    pub fn places(&self, reader: &SegmentReader) -> tantivy::Result<Option<Places>> {
        let index = reader.inverted_index(self.term.field())?;
        let postings = index.read_postings(&self.term, IndexRecordOption::WithFreqsAndPositions)?;
        Ok(postings.map(|postings| Places {
            postings,
            positions: Vec::new(),
        }))
    }
}

/// The places of a word in one document after another.
pub struct Places {
    postings: SegmentPostings,
    positions: Vec<u32>,
}

impl Places {
    /// The first document that has the word, from the current one on.
    pub fn doc(&self) -> DocId {
        self.postings.doc()
    }

    /// Goes to `doc`, or to the first one after it that has the word; whether `doc` does.
    pub fn is_at(&mut self, doc: DocId) -> bool {
        if self.postings.doc() < doc {
            self.postings.seek(doc);
        }
        self.postings.doc() == doc
    }

    /// How often the current document has the word.
    pub fn count(&self) -> f32 {
        self.postings.term_freq().as_()
    }

    /// Where it has it, counted from 1. A field without places has the word at 0.
    pub fn positions(&mut self) -> Vec<f32> {
        self.postings.positions(&mut self.positions);
        if self.positions.is_empty() {
            return vec![0.0];
        }
        let positions = self.positions.iter();
        positions.map(|position| (position + 1).as_()).collect()
    }
}
