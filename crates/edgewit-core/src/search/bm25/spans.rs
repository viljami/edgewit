//! The documents of a phrase whose parts may differ in length, scored as Lucene's `SpanWeight` does: by how often it is
//! in a document, with the idf of all its words.

use std::collections::BTreeSet;

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED, Term,
    postings::{Postings, SegmentPostings},
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
    schema::IndexRecordOption,
};

use super::{
    Norms, Stats,
    explain::{Scored, shown_part},
    int_to_byte4, norms, u32_f32,
};
use crate::{
    search::spans::{Found, Of, any, near},
    stop::Pace,
};

/// A span with the terms to look for.
#[derive(Debug, Clone)]
pub enum Part {
    Word(Term),
    Near(Vec<Part>),
    Any(Vec<Part>),
    Gap(u32),
}

impl Part {
    /// Adds the terms in it to `terms`.
    pub fn terms<'a>(&'a self, terms: &mut BTreeSet<&'a Term>) {
        match self {
            Self::Word(term) => {
                terms.insert(term);
            }
            Self::Near(parts) | Self::Any(parts) => {
                for part in parts {
                    part.terms(terms);
                }
            }
            Self::Gap(_) => {}
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpansQuery {
    pub field: tantivy::schema::Field,
    pub path: String,
    pub part: Part,
    pub boost: f32,
    pub idf: f32,
    /// How many documents hold each word.
    pub doc_freqs: Vec<u64>,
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
            norms: norms(reader, &self.path),
            cache: self.stats.norm_cache(),
            weight: boost * self.boost * self.idf,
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
        let length = norms(reader, &self.path).map_or(0, |norms| norms.first(doc));
        Ok(self.stats.explain(&Scored {
            shown: &shown_part(&self.path, &self.part),
            doc,
            score,
            boost: self.boost,
            idf: self.idf,
            doc_freqs: &self.doc_freqs,
            is_sum: self.doc_freqs.len() > 1,
            freq: u32_f32(count(&places.found(doc))),
            freq_name: "phraseFreq",
            length: int_to_byte4(length),
        }))
    }
}

impl SpansQuery {
    fn places(&self, reader: &SegmentReader, part: &Part) -> tantivy::Result<Places> {
        let all = |parts: &[Part]| -> tantivy::Result<Vec<Places>> {
            parts.iter().map(|part| self.places(reader, part)).collect()
        };
        Ok(match part {
            Part::Word(term) => {
                let index = reader.inverted_index(self.field)?;
                let option = IndexRecordOption::WithFreqsAndPositions;
                Places::Word(index.read_postings(term, option)?.map(Box::new))
            }
            Part::Near(parts) => Places::Near(all(parts)?),
            Part::Any(parts) => Places::Any(all(parts)?),
            Part::Gap(width) => Places::Gap(*width),
        })
    }
}

/// A [`Part`] in a segment.
enum Places {
    /// `None` without the word in the segment.
    Word(Option<Box<SegmentPostings>>),
    Near(Vec<Places>),
    Any(Vec<Places>),
    Gap(u32),
}

impl Places {
    /// The first document at or after `target` that may hold the span: it has the words.
    fn seek(&mut self, target: DocId) -> DocId {
        match self {
            Self::Word(None) => TERMINATED,
            Self::Word(Some(postings)) => {
                if postings.doc() < target {
                    postings.seek(target);
                }
                postings.doc()
            }
            Self::Any(parts) => {
                let docs = parts.iter_mut().map(|part| part.seek(target));
                docs.min().unwrap_or(TERMINATED)
            }
            Self::Near(parts) => {
                let mut target = target;
                let mut pace = Pace::default();
                loop {
                    let next = parts
                        .iter_mut()
                        .filter(|part| !matches!(part, Self::Gap(_)))
                        .fold(target, |target, part| part.seek(target));
                    if next == target || next == TERMINATED {
                        return next;
                    }
                    if pace.late() {
                        return TERMINATED;
                    }
                    target = next;
                }
            }
            Self::Gap(_) => target,
        }
    }

    /// How many documents may hold the span, at most.
    fn size_hint(&self) -> u32 {
        match self {
            Self::Word(postings) => postings.as_ref().map_or(0, DocSet::size_hint),
            Self::Any(parts) => {
                let hints = parts.iter().map(Self::size_hint);
                hints.fold(0, u32::saturating_add)
            }
            Self::Near(parts) => parts.iter().map(Self::size_hint).min().unwrap_or(0),
            Self::Gap(_) => u32::MAX,
        }
    }

    /// Where the span is in `doc`, which [`Places::seek`] went to.
    fn found(&mut self, doc: DocId) -> Vec<Found<()>> {
        match self {
            Self::Word(Some(postings)) if postings.doc() == doc => {
                let mut positions = Vec::new();
                postings.positions(&mut positions);
                positions
                    .into_iter()
                    .map(|start| Found {
                        start,
                        end: start + 1,
                        marks: (),
                    })
                    .collect()
            }
            Self::Any(parts) => any(parts.iter_mut().map(|part| part.found(doc)).collect()),
            Self::Near(parts) => {
                let parts: Vec<Of<()>> = parts
                    .iter_mut()
                    .map(|part| match part {
                        Self::Gap(width) => Of::Gap(*width),
                        part => Of::Found(part.found(doc)),
                    })
                    .collect();
                near(&parts)
            }
            Self::Word(_) | Self::Gap(_) => Vec::new(),
        }
    }
}

fn count<T>(found: &[T]) -> u32 {
    u32::try_from(found.len()).unwrap_or(u32::MAX)
}

struct SpansScorer {
    part: Places,
    norms: Option<Norms>,
    cache: [f32; 256],
    weight: f32,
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
            self.freq = u32_f32(count(&self.part.found(self.doc)));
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
        let inverse = self.cache[usize::from(int_to_byte4(length))];
        self.weight - self.weight / (1.0 + self.freq * inverse)
    }
}

#[cfg(test)]
mod tests;
