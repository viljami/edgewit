//! The documents of a phrase whose parts may differ in length, scored as Lucene's `SpanWeight` does: by how often it is
//! in a document, with the idf of all its words.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED, Term,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    Norms, Stats,
    explain::{PER_FIELD, Scored, shown_part},
    f32_of, int_to_byte4, norms,
    weigher::Weigher,
};
use crate::{
    search::spans::{found::Found, part::Part},
    similarity::Held,
    stop::Pace,
};

/// A word of a field, with the term to look for.
#[derive(Debug, Clone)]
pub struct Placed {
    pub path: String,
    pub term: Term,
}

#[derive(Debug, Clone)]
pub struct SpansQuery {
    pub field: tantivy::schema::Field,
    pub path: String,
    pub part: Part<Placed>,
    pub boost: f32,
    pub idf: f32,
    /// How often the field has each word.
    pub held: Vec<Held>,
    pub stats: Stats,
}

impl Query for SpansQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for SpansQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let mut scorer = SpansScorer {
            part: self.places(reader, &self.part)?,
            norms: self.norms(reader),
            weigher: Weigher::of(&self.stats, &self.held, (boost * self.boost, self.idf)),
            doc: 0,
            freq: 0.0,
        };
        scorer.settle(0);
        Ok(Box::new(scorer))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "Document #({doc}) does not match"
            )));
        }
        let score = scorer.score();
        let mut places = self.places(reader, &self.part)?;
        places.seek(doc);
        let length = self.norms(reader).map_or(0, |norms| norms.first(doc));
        Ok(self.stats.explain(&Scored {
            shown: &shown_part(&self.part),
            similarity: PER_FIELD,
            doc,
            score,
            boost: self.boost,
            idf: self.idf,
            held: &self.held,
            is_sum: self.held.len() > 1,
            freq: frequency(&places.found(doc)),
            freq_name: "phraseFreq",
            length: int_to_byte4(length),
        }))
    }
}

impl SpansQuery {
    fn norms(&self, reader: &SegmentReader) -> Option<Norms> {
        norms(reader, &self.path, self.stats.weighing.length)
    }

    fn places(&self, reader: &SegmentReader, part: &Part<Placed>) -> tantivy::Result<Places> {
        Places::open(reader, self.field, part)
    }
}

/// How often a span is there, each counting less the wider it is, added up as Lucene does.
fn frequency(found: &[Found<()>]) -> f32 {
    found.iter().fold(0.0, |freq, span| {
        f32_of(f64::from(freq) + 1.0 / (1.0 + f64::from(span.width)))
    })
}

struct SpansScorer {
    part: Places,
    norms: Option<Norms>,
    weigher: Weigher,
    doc: DocId,
    freq: f32,
}

impl SpansScorer {
    /// Goes to the first document at or after `target` that has the span.
    fn settle(&mut self, mut target: DocId) -> DocId {
        let mut pace = Pace::default();
        loop {
            self.doc = self.part.seek(target);
            if self.doc == TERMINATED {
                return TERMINATED;
            }
            self.freq = frequency(&self.part.found(self.doc));
            if self.freq > 0.0 {
                return self.doc;
            }
            if pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            target = self.doc + 1;
        }
    }
}

impl DocSet for SpansScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.settle(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.settle(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}

impl Scorer for SpansScorer {
    fn score(&mut self) -> Score {
        let length = self.norms.as_ref().map_or(0, |norms| norms.first(self.doc));
        self.weigher.score(self.freq, int_to_byte4(length))
    }
}

mod places;
#[cfg(test)]
mod tests;

use places::Places;
